//! Why an attribute has its value: what changed its Base Value, what active effects make of that, and
//! the input, ability and effect behind each.
//!
//! The answer comes from playing the run again and taking the [notes](kepler_ugas::trace()) of UGAS on
//! the way. So it needs nothing in the state, and it works for each game that uses UGAS.

use crate::diff::Name;
use crate::file::{Replay, Timed};
use crate::run::{Diverged, Game, Step, seek, watch};
use crate::ugas::{Wrong, find};
use kepler_ecs::{Entity, World};
use kepler_ugas::content::{Content, Operation};
use kepler_ugas::{
    AbilityId, ActiveModifier, AppliedBy, AttributeId, EffectId, GrantHandle, Handle, Note, Noted,
    View,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::num::NonZeroU32;

pub use kepler_ugas::Side;

/// What [`why`] needs from a game that uses UGAS.
pub trait Explain: Game {
    fn entity(&self, name: &str) -> Option<Entity>;

    /// The name of an entity, for people. `None` if it has none or is gone.
    fn name(&self, entity: Entity) -> Option<String>;

    /// The input that made this entity use an ability in the tick that just ran, as an index.
    /// `inputs` has all of the run until then, the last one at the end.
    ///
    /// Only for games where a system starts abilities. If [`input`](Game::input) does it, the input is
    /// known.
    fn behind(&self, _owner: Entity, _inputs: &[Timed<Self::Input>]) -> Option<usize> {
        None
    }

    /// What in the game applied this effect of `target`, if no input or ability did. Asked in the
    /// first state that has the effect.
    fn source(&self, _target: Entity, _effect: Handle) -> Option<Source> {
        None
    }
}

/// Something in a game that applies effects, such as the region `AcidPit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub kind: &'static str,
    pub name: String,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.kind, Name(&self.name))
    }
}

/// Why an attribute has its value at a tick.
///
/// Every tick in here is the first one whose state shows what happened, as in a
/// [`Replay`]: an input shows at its own tick, and what a tick did shows at the next one.
///
/// The parts add up: `start`, then all changes, gives `base`. That, then the modifiers in their order
/// and the clamp, gives `value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Why<I> {
    pub entity: String,
    pub attribute: String,
    pub tick: u64,
    /// The Current Value.
    pub value: f64,
    /// The Base Value at `since`.
    pub start: f64,
    /// The first tick of the replay, or the one at which the entity got its attributes.
    pub since: u64,
    /// How many changes came before `changes`.
    pub earlier: u64,
    /// The last changes of the Base Value, the oldest first.
    pub changes: Vec<Change<I>>,
    /// How many executions left the Base Value as it was, such as damage at 0 health.
    pub idle: u64,
    pub base: f64,
    /// What active effects do now, in the order it counts.
    pub modifiers: Vec<Modifier<I>>,
    /// The bound that holds the Current Value.
    pub clamped: Option<Clamp>,
}

/// One execution of an effect that changed the Base Value: `from`, clamped, all parts in their order,
/// clamped.
#[derive(Clone, Debug, PartialEq)]
pub struct Change<I> {
    pub tick: u64,
    pub from: f64,
    /// If the value was out of its bounds before.
    pub clamped_first: Option<Clamp>,
    pub parts: Vec<(Operation, f64)>,
    pub clamped: Option<Clamp>,
    pub to: f64,
    pub by: Applied<I>,
}

/// What an active effect does to the Current Value.
#[derive(Clone, Debug, PartialEq)]
pub struct Modifier<I> {
    pub operation: Operation,
    pub value: f64,
    /// `Multiply` modifiers in one channel add up before they multiply.
    pub channel: Option<String>,
    /// The value after this modifier and those before it. `None` if it doesn't count, because an
    /// `Override` takes the place of all others.
    pub to: Option<f64>,
    pub by: Applied<I>,
}

/// A bound of the attribute that changed a value.
#[derive(Clone, Debug, PartialEq)]
pub struct Clamp {
    pub side: Side,
    pub to: f64,
    /// The attribute that is the bound. `None` if it is a number.
    pub by: Option<String>,
}

/// An application of an effect, and what led to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Applied<I> {
    pub effect: String,
    pub level: NonZeroU32,
    /// `None` if the replay begins after it.
    pub tick: Option<u64>,
    /// The effect on the same entity whose end applied this one.
    pub after: Option<String>,
    /// The ability that applied it, or that applied the effect that ended.
    pub cast: Option<Cast>,
    /// What started all this.
    pub cause: Cause<I>,
    /// What in the game applied it, or the effect that ended. `None` if the game doesn't say.
    pub source: Option<Source>,
}

/// An ability that an entity used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cast {
    pub ability: String,
    /// `None` if the entity has no name or is gone.
    pub owner: Option<String>,
    /// `None` if the replay begins after it.
    pub tick: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cause<I> {
    Input(Timed<I>),
    /// No input that is known: a system of the game.
    Game,
    /// It happened before the replay begins.
    Before,
}

/// Why there is no answer.
#[derive(Debug, PartialEq)]
pub enum Unexplained<E> {
    /// The path names no attribute, or two.
    Path(Wrong),
    Diverged(Diverged<E>),
}

impl<E: fmt::Display> fmt::Display for Unexplained<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(wrong) => wrong.fmt(f),
            Self::Diverged(diverged) => diverged.fmt(f),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for Unexplained<E> {}

/// Explains the value of `path`, such as `walker.Health`, at a tick after the inputs of that tick. For
/// `walker.Health.base` the answer is the same, because it has the Base Value too.
///
/// It plays the whole run up to the tick, and first looks for the attribute from the nearest snapshot.
/// Of the changes of the Base Value it gives the last `most`, and counts the others.
///
/// Call [`Replay::fits`] first, as for [`play`](crate::play).
///
/// # Errors
/// If there is no such attribute or tick, or the run differs from the recorded one.
pub fn why<G: Explain>(
    replay: &Replay<G::Input>,
    fresh: impl Fn() -> G,
    path: &str,
    tick: u64,
    most: usize,
) -> Result<Why<G::Input>, Unexplained<G::Error>> {
    let game = seek(replay, fresh(), tick).map_err(Unexplained::Diverged)?;
    let found = find(game.world(), path, |name| game.entity(name)).map_err(Unexplained::Path)?;

    let mut history = History::new(found.entity, AttributeId::of(&found.attribute), most);
    let mut game = fresh();
    watch(replay, &mut game, tick, |game, step| {
        history.see(game, step, &replay.inputs);
    })
    .map_err(Unexplained::Diverged)?;

    let view = kepler_ugas::view(game.world(), found.entity);
    let view = view.expect("the entity had a controller at this tick a moment ago");
    let names = Names {
        content: &kepler_ugas::content_of(game.world()),
        view: &view,
        inputs: &replay.inputs,
    };
    Ok(history.explain(&names, found.name, found.attribute, tick))
}

/// As [`Cause`], with the index of the input.
#[derive(Clone, Copy)]
enum Root {
    Input(usize),
    Game,
    Before,
}

/// As [`Cast`].
#[derive(Clone)]
struct Used {
    ability: AbilityId,
    owner: Option<String>,
    tick: Option<u64>,
    root: Root,
}

/// Where an application came from.
#[derive(Clone)]
struct Origin {
    tick: Option<u64>,
    after: Option<EffectId>,
    used: Option<Used>,
    root: Root,
    source: Option<Source>,
}

impl Origin {
    const BEFORE: Self = Self {
        tick: None,
        after: None,
        used: None,
        root: Root::Before,
        source: None,
    };
}

/// A [`Change`] whose effect has no name yet.
struct Written {
    tick: u64,
    effect: EffectId,
    level: NonZeroU32,
    write: kepler_ugas::Write,
    origin: Origin,
}

/// What happened to one attribute so far.
struct History {
    target: Entity,
    attribute: AttributeId,
    most: usize,
    since: u64,
    /// `None` until something changes it.
    start: Option<f64>,
    earlier: u64,
    idle: u64,
    changes: VecDeque<Written>,
    /// Of the effects that the target has, active or in a queue. Nothing asks for the others again.
    origins: BTreeMap<Handle, Origin>,
    /// The abilities that run now, of all entities.
    used: BTreeMap<(Entity, GrantHandle), Used>,
}

impl History {
    fn new(target: Entity, attribute: AttributeId, most: usize) -> Self {
        Self {
            target,
            attribute,
            most,
            since: 0,
            start: None,
            earlier: 0,
            idle: 0,
            changes: VecDeque::new(),
            origins: BTreeMap::new(),
            used: BTreeMap::new(),
        }
    }

    fn see<G: Explain>(&mut self, game: &mut G, step: Step, inputs: &[Timed<G::Input>]) {
        let tick = game.world().tick();
        if step == Step::Begin {
            kepler_ugas::trace(game.world_mut());
            self.reset(game, tick);
        }
        for Note { target, what } in kepler_ugas::take_notes(game.world_mut()) {
            match what {
                Noted::Reset if target == self.target => self.reset(game, tick),
                Noted::Cast { grant, ability } => {
                    let root = match step {
                        Step::Input(index) => Root::Input(index),
                        Step::Begin | Step::Tick => {
                            // The tick that ran had the inputs of the ticks before this one.
                            let known = inputs.partition_point(|input| input.tick < tick);
                            let behind = game.behind(target, &inputs[..known]);
                            behind.map_or(Root::Game, Root::Input)
                        }
                    };
                    let used = Used {
                        ability,
                        owner: game.name(target),
                        tick: Some(tick),
                        root,
                    };
                    self.used.insert((target, grant), used);
                }
                Noted::Applied { handle, by } if target == self.target => {
                    let origin = self.origin(game, step, handle, by);
                    self.origins.insert(handle, origin);
                }
                Noted::Wrote {
                    handle,
                    effect,
                    level,
                    write,
                } if target == self.target && write.attribute == self.attribute => {
                    // One that waited when the replay began has none.
                    let origin = self.origins.get(&handle).cloned();
                    self.write(Written {
                        tick,
                        effect,
                        level,
                        write,
                        origin: origin.unwrap_or(Origin::BEFORE),
                    });
                }
                Noted::Reset | Noted::Applied { .. } | Noted::Wrote { .. } => {}
            }
        }
        self.forget(game.world());
    }

    /// Drops what no later note can name, so that a long run needs no more memory than a short one.
    ///
    /// Only call it after all notes of a step. An effect that ended in the step is gone from the world,
    /// but the notes of what its end applied still name it.
    fn forget(&mut self, world: &World) {
        let left: BTreeSet<Handle> = kepler_ugas::view(world, self.target)
            .map(|view| view.handles().collect())
            .unwrap_or_default();
        self.origins.retain(|handle, _| left.contains(handle));
        self.used.retain(|(owner, grant), _| {
            kepler_ugas::view(world, *owner).is_some_and(|view| view.is_active(*grant))
        });
    }

    /// Begins at this tick. Of the effects that are active already, the state knows who applied them.
    fn reset<G: Explain>(&mut self, game: &G, tick: u64) {
        self.since = tick;
        self.start = None;
        self.earlier = 0;
        self.idle = 0;
        self.changes.clear();
        self.origins.clear();
        let Some(view) = kepler_ugas::view(game.world(), self.target) else {
            return;
        };
        for active in view.effects() {
            let used = active.ability.map(|ability| Used {
                ability,
                owner: active.instigator.and_then(|owner| game.name(owner)),
                tick: None,
                root: Root::Before,
            });
            let origin = Origin {
                source: match used {
                    Some(_) => None,
                    None => game.source(self.target, active.handle),
                },
                used,
                ..Origin::BEFORE
            };
            self.origins.insert(active.handle, origin);
        }
    }

    fn origin<G: Explain>(&self, game: &G, step: Step, handle: Handle, by: AppliedBy) -> Origin {
        let tick = Some(game.world().tick());
        match by {
            AppliedBy::Call => {
                let (root, source) = match step {
                    Step::Input(index) => (Root::Input(index), None),
                    Step::Begin | Step::Tick => (Root::Game, game.source(self.target, handle)),
                };
                Origin {
                    tick,
                    after: None,
                    used: None,
                    root,
                    source,
                }
            }
            AppliedBy::Ability {
                owner,
                grant,
                ability,
            } => {
                let used = self.used.get(&(owner, grant)).cloned();
                // It started before the replay.
                let used = used.unwrap_or_else(|| Used {
                    ability,
                    owner: game.name(owner),
                    tick: None,
                    root: Root::Before,
                });
                Origin {
                    tick,
                    after: None,
                    root: used.root,
                    used: Some(used),
                    source: None,
                }
            }
            AppliedBy::Expiry { handle, effect } => {
                let ended = self.origins.get(&handle).cloned();
                Origin {
                    tick,
                    after: Some(effect),
                    ..ended.unwrap_or(Origin::BEFORE)
                }
            }
        }
    }

    fn write(&mut self, written: Written) {
        self.start.get_or_insert(written.write.from);
        if written.write.from == written.write.to {
            self.idle += 1;
            return;
        }
        self.changes.push_back(written);
        if self.changes.len() > self.most {
            self.changes.pop_front();
            self.earlier += 1;
        }
    }

    fn explain<I: Clone>(
        self,
        names: &Names<'_, I>,
        entity: String,
        attribute: String,
        tick: u64,
    ) -> Why<I> {
        const SAME: &str = "it was read a moment ago";
        let (id, view) = (self.attribute, names.view);
        let base = view.base(id).expect(SAME);
        let modifiers = in_order(base, view.modifiers(id).collect());
        let modifiers = modifiers.into_iter().map(|(modifier, to)| {
            let active = modifier.effect;
            let origin = self.origins.get(&active.handle);
            Modifier {
                operation: modifier.operation,
                value: modifier.value,
                channel: modifier.channel.map(Into::into),
                to,
                by: names.applied(
                    active.effect,
                    active.level,
                    origin.unwrap_or(&Origin::BEFORE),
                ),
            }
        });
        let changes = self.changes.iter().map(|written| {
            let write = &written.write;
            Change {
                tick: written.tick,
                from: write.from,
                clamped_first: write.clamped_first.map(|c| names.clamp(c)),
                parts: write.changes.clone(),
                clamped: write.clamped.map(|c| names.clamp(c)),
                to: write.to,
                by: names.applied(written.effect, written.level, &written.origin),
            }
        });
        Why {
            entity,
            attribute,
            tick,
            value: view.current(id).expect(SAME),
            start: self.start.unwrap_or(base),
            since: self.since,
            earlier: self.earlier,
            changes: changes.collect(),
            idle: self.idle,
            base,
            modifiers: modifiers.collect(),
            clamped: view.clamp(id).map(|c| names.clamp(c)),
        }
    }
}

/// Sorts modifiers into the order of UGAS §5.3, each with the value after it. `modifiers` are in the
/// order they became active.
fn in_order(
    base: f64,
    mut modifiers: Vec<ActiveModifier<'_>>,
) -> Vec<(ActiveModifier<'_>, Option<f64>)> {
    let mut channels: Vec<&str> = vec![];
    let products = modifiers
        .iter()
        .filter(|m| m.operation == Operation::Multiply);
    for channel in products.filter_map(|m| m.channel) {
        if !channels.contains(&channel) {
            channels.push(channel);
        }
    }
    let place = |m: &ActiveModifier<'_>| match (m.operation, m.channel) {
        (Operation::Add, _) => (0, 0, 0),
        (Operation::Multiply, None) => (1, 0, 0),
        (Operation::Multiply, Some(channel)) => (
            2,
            channels.iter().position(|c| *c == channel).unwrap_or(0),
            0,
        ),
        (Operation::AddPost, _) => (3, 0, 0),
        (Operation::Override, _) => (4, 0, m.priority),
    };
    // Stable, so that of two equal overrides the one that was applied last is the last one here too.
    modifiers.sort_by_key(place);
    if modifiers
        .last()
        .is_some_and(|m| m.operation == Operation::Override)
    {
        let last = modifiers.len() - 1;
        let modifiers = modifiers.into_iter().enumerate();
        return modifiers
            .map(|(i, m)| (m, (i == last).then_some(m.value)))
            .collect();
    }

    // The steps are those of the pipeline itself, so that also the rounding is the same.
    let (mut flat, mut factor, mut post) = (base, 1.0, 0.0);
    let mut open: Option<(&str, f64)> = None;
    let mut result = vec![];
    for m in modifiers {
        match (m.operation, m.channel) {
            (Operation::Multiply, Some(channel)) => {
                let bonus = match open {
                    Some((name, bonus)) if name == channel => bonus,
                    _ => {
                        factor *= open.map_or(1.0, |(_, bonus)| 1.0 + bonus);
                        0.0
                    }
                };
                open = Some((channel, bonus + (m.value - 1.0)));
            }
            (Operation::Multiply, None) => factor *= m.value,
            (Operation::Add, _) => flat += m.value,
            (Operation::AddPost, _) => post += m.value,
            (Operation::Override, _) => unreachable!("it would be the last one"),
        }
        let factor = factor * open.map_or(1.0, |(_, bonus)| 1.0 + bonus);
        result.push((m, Some(flat * factor + post)));
    }
    result
}

/// Turns ids into names, and indices into inputs.
struct Names<'a, I> {
    content: &'a Content,
    /// Of the entity to explain.
    view: &'a View<'a>,
    inputs: &'a [Timed<I>],
}

impl<I: Clone> Names<'_, I> {
    fn effect(&self, id: EffectId) -> String {
        let effect = self.content.effect(id);
        effect.expect("the run used it").name.clone()
    }

    fn clamp(&self, clamp: kepler_ugas::Clamp) -> Clamp {
        let mut attributes = self.view.attributes();
        Clamp {
            side: clamp.side,
            to: clamp.to,
            by: clamp
                .by
                .and_then(|id| attributes.find(|name| AttributeId::of(name) == id))
                .map(Into::into),
        }
    }

    fn applied(&self, effect: EffectId, level: NonZeroU32, origin: &Origin) -> Applied<I> {
        Applied {
            effect: self.effect(effect),
            level,
            tick: origin.tick,
            after: origin.after.map(|id| self.effect(id)),
            cast: origin.used.as_ref().map(|used| Cast {
                ability: {
                    let ability = self.content.ability(used.ability);
                    ability.expect("the run used it").name.clone()
                },
                owner: used.owner.clone(),
                tick: used.tick,
            }),
            cause: match origin.root {
                Root::Input(index) => Cause::Input(self.inputs[index].clone()),
                Root::Game => Cause::Game,
                Root::Before => Cause::Before,
            },
            source: origin.source.clone(),
        }
    }
}

impl<I> fmt::Display for Why<I> {
    /// A few lines for people and agents.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (entity, attribute) = (Name(&self.entity), Name(&self.attribute));
        write!(f, "{entity}.{attribute} is {}", self.value)?;
        writeln!(f, " at tick {}", self.tick)?;
        write!(f, "base value {}", self.base)?;
        if self.earlier == 0 && self.changes.is_empty() {
            write!(f, ", the same since tick {}", self.since)?;
        } else {
            write!(f, ", from {} at tick {}:", self.start, self.since)?;
        }
        if self.earlier > 0 {
            let to = self.changes.first().map_or(self.base, |c| c.from);
            write!(f, "\n  {} earlier changes -> {to}", self.earlier)?;
        }
        for change in &self.changes {
            write!(f, "\n  tick {}: ", change.tick)?;
            if let Some(clamp) = &change.clamped_first {
                write!(f, "{clamp}, then ")?;
            }
            for (i, (operation, value)) in change.parts.iter().enumerate() {
                let comma = if i == 0 { "" } else { ", " };
                write!(f, "{comma}{}", part(*operation, *value))?;
            }
            write!(f, " from {} -> {}", change.by, change.to)?;
            if let Some(clamp) = &change.clamped {
                write!(f, ", {clamp}")?;
            }
        }
        if self.idle > 0 {
            write!(f, "\n  {} more executions left it as it was", self.idle)?;
        }
        if self.modifiers.is_empty() {
            write!(f, "\nno active effect modifies it")?;
        } else {
            write!(f, "\nactive modifiers, in the order they count:")?;
        }
        for modifier in &self.modifiers {
            write!(f, "\n  {}", part(modifier.operation, modifier.value))?;
            match (&modifier.channel, modifier.operation) {
                (Some(channel), Operation::Multiply) => {
                    write!(f, " in channel {}", Name(channel))?;
                }
                (_, Operation::AddPost) => write!(f, " after multiplying")?,
                _ => {}
            }
            write!(f, " from {}", modifier.by)?;
            match modifier.to {
                Some(to) => write!(f, " -> {to}")?,
                None => write!(f, ", doesn't count: the value is overridden")?,
            }
        }
        if let Some(clamp) = &self.clamped {
            write!(f, "\n{clamp}")?;
        }
        Ok(())
    }
}

fn part(operation: Operation, value: f64) -> String {
    match operation {
        Operation::Add | Operation::AddPost => format!("{value:+}"),
        Operation::Multiply => format!("x{value}"),
        Operation::Override => format!("set to {value}"),
    }
}

impl fmt::Display for Clamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let side = match self.side {
            Side::Min => "minimum",
            Side::Max => "maximum",
        };
        write!(f, "held at the {side} {}", self.to)?;
        match &self.by {
            Some(attribute) => write!(f, " by {}", Name(attribute)),
            None => Ok(()),
        }
    }
}

impl<I> fmt::Display for Applied<I> {
    /// Such as `GE_Damage, applied by GA_Spark of dummy, cast at tick 12 by an input`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Name(&self.effect))?;
        if self.level > NonZeroU32::MIN {
            write!(f, " level {}", self.level)?;
        }
        if let Some(after) = &self.after {
            write!(f, ", applied when {} ended, which was", Name(after))?;
        } else {
            f.write_str(",")?;
        }
        f.write_str(" applied")?;
        let mut tick = self.tick.filter(|_| self.after.is_none());
        if let Some(cast) = &self.cast {
            write!(f, " by {} of ", Name(&cast.ability))?;
            match &cast.owner {
                Some(owner) => write!(f, "{}", Name(owner))?,
                None => f.write_str("an entity without a name")?,
            }
            f.write_str(", cast")?;
            tick = cast.tick;
        }
        if let Some(tick) = tick {
            write!(f, " at tick {tick}")?;
        }
        if let Some(source) = &self.source {
            write!(f, " by {source}")?;
        }
        match &self.cause {
            Cause::Input(input) if tick == Some(input.tick) => f.write_str(" by an input"),
            Cause::Input(input) => write!(f, " by an input of tick {}", input.tick),
            Cause::Game if self.source.is_some() => Ok(()),
            Cause::Game => f.write_str(" by the game"),
            Cause::Before => f.write_str(" before the replay begins"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::Header;
    use crate::run::Recorder;
    use kepler_ecs::Schedule;
    use kepler_ugas::content::{
        AbilityDef, AbilityGrant, AttributeDef, AttributeSet, ControllerDef, Definitions, Duration,
        EffectDef, ExecutionPolicy, Magnitude, Modifier, Task,
    };
    use kepler_ugas::{ControllerId, EffectSpec};
    use std::sync::Arc;

    /// One entity. An input is the name of an effect to apply to it, or of an ability to use.
    struct Solo {
        world: World,
        schedule: Schedule,
        walker: Entity,
    }

    impl Solo {
        fn new() -> Self {
            let mut world = World::new();
            kepler_ugas::install(&mut world, content());
            let walker = world.spawn();
            let unit = ControllerId::of("GC_Unit");
            kepler_ugas::add_controller(&mut world, walker, unit, 7).unwrap();
            let mut schedule = Schedule::new();
            schedule.add("ugas", kepler_ugas::tick);
            Self {
                world,
                schedule,
                walker,
            }
        }
    }

    impl Game for Solo {
        const NAME: &'static str = "solo";

        type Input = String;
        type Error = String;

        fn input(&mut self, name: &String) -> Result<(), String> {
            let (world, walker) = (&mut self.world, self.walker);
            let refused = if name.starts_with("GA_") {
                let ability = AbilityId::of(name);
                let used = kepler_ugas::activate_by_name(world, walker, ability, None);
                used.err().map(|why| format!("{why:?}"))
            } else {
                let spec = EffectSpec::new(EffectId::of(name));
                let applied = kepler_ugas::apply(world, walker, spec);
                applied.err().map(|why| format!("{why:?}"))
            };
            refused.map_or(Ok(()), Err)
        }

        fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
            self.schedule.tick(&mut self.world)
        }

        fn world(&self) -> &World {
            &self.world
        }

        fn world_mut(&mut self) -> &mut World {
            &mut self.world
        }
    }

    impl Explain for Solo {
        fn entity(&self, name: &str) -> Option<Entity> {
            (name == "walker").then_some(self.walker)
        }

        fn name(&self, _: Entity) -> Option<String> {
            Some("walker".into())
        }
    }

    /// `GE_Fuse` waits for the one before it and ends in `GE_Bang`. `GE_Wand` lends an ability that
    /// hits after a while, under a new grant each time.
    fn content() -> Arc<Content> {
        let health = AttributeId::of("Health");
        let instant = |name: &str, value| EffectDef {
            name: name.into(),
            modifiers: vec![Modifier {
                attribute: health,
                operation: Operation::Add,
                magnitude: Magnitude::Value(value),
                channel: None,
            }],
            ..EffectDef::default()
        };
        let lasting = |name: &str, seconds| EffectDef {
            name: name.into(),
            duration: Duration::HasDuration(Magnitude::Value(seconds)),
            ..EffectDef::default()
        };
        let zap = AbilityId::of("GA_Zap");
        let effects = vec![
            instant("GE_Hit", -1.0),
            instant("GE_Bang", -2.0),
            instant("GE_Zap", -4.0),
            EffectDef {
                execution_policy: ExecutionPolicy::RunInSequence,
                expiration_effects: vec![EffectId::of("GE_Bang")],
                ..lasting("GE_Fuse", 0.1)
            },
            EffectDef {
                granted_abilities: vec![AbilityGrant::new(zap)],
                ..lasting("GE_Wand", 0.2)
            },
        ];
        let content = Content::new(Definitions {
            effects,
            abilities: vec![AbilityDef {
                name: "GA_Zap".into(),
                tasks: vec![
                    Task::WaitDelay(0.1),
                    Task::ApplyEffectToOwner(EffectId::of("GE_Zap")),
                ],
                ..AbilityDef::default()
            }],
            controllers: vec![ControllerDef {
                name: "GC_Unit".into(),
                attribute_sets: vec![AttributeSet {
                    name: "Stats".into(),
                    attributes: vec![AttributeDef {
                        name: "Health".into(),
                        base: 10_000.0,
                        min: None,
                        max: None,
                    }],
                }],
                ..ControllerDef::default()
            }],
            ..Definitions::default()
        });
        Arc::new(content.unwrap())
    }

    #[test]
    fn a_long_run_keeps_only_what_can_still_be_asked_for() {
        const ROUNDS: u64 = 60;
        let header = Header {
            build: 1,
            content: 2,
            scripts: 0,
            seed: 7,
        };
        let mut recorder = Recorder::new(Solo::new(), header, 0);
        for _ in 0..ROUNDS {
            for name in ["GE_Hit", "GE_Fuse", "GE_Fuse", "GE_Wand", "GA_Zap"] {
                recorder.input(name.into()).unwrap();
            }
            recorder.advance(20).unwrap();
        }
        let (replay, _) = recorder.finish().unwrap();
        let last = replay.last();

        let mut game = Solo::new();
        let mut history = History::new(game.walker, AttributeId::of("Health"), 4);
        let mut most = (0, 0, 0);
        watch(&replay, &mut game, last, |game, step| {
            history.see(game, step, &replay.inputs);
            most.0 = most.0.max(history.origins.len());
            most.1 = most.1.max(history.used.len());
            most.2 = most.2.max(history.changes.len());
        })
        .unwrap();
        // Two fuses and the wand, the ability of the wand, and as many changes as asked for.
        assert_eq!(most, (3, 1, 4));
        assert_eq!((history.origins.len(), history.used.len()), (0, 0));

        let answer = why(&replay, Solo::new, "walker.Health", last, 4).unwrap();
        assert_eq!((answer.earlier, answer.idle), ((ROUNDS - 1) * 4, 0));
        assert_eq!(answer.base, 10_000.0 - 9.0 * ROUNDS as f64);
        let by = answer.changes.iter().map(|change| change.by.to_string());
        assert_eq!(
            by.collect::<Vec<_>>(),
            [
                "GE_Hit, applied at tick 1180 by an input",
                "GE_Zap, applied by GA_Zap of walker, cast at tick 1180 by an input",
                "GE_Bang, applied when GE_Fuse ended, which was applied by an input of tick 1180",
                "GE_Bang, applied when GE_Fuse ended, which was applied by an input of tick 1180",
            ]
        );
    }
}
