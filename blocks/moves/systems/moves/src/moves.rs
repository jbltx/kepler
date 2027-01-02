//! Each tick, every unit with `moves_unit` that has `MoveStop` while it does a move tries
//! `MoveStopAbility`, which cancels the abilities with a tag below `Move`. The moves take back the
//! effects of their parts as they are cancelled, so the unit is left with none of their tags.
//!
//! UGAS keeps a move from starting while the unit has a tag that blocks it, but has nothing that
//! ends an ability that runs when its owner gets a tag. That is all this system adds.

use kepler_sdk::{Access, System, Tick, component};

/// Any value: it makes the entity a unit whose moves a tag stops. Only read.
const UNIT: &str = "moves_unit";
/// Each move gives its unit a tag below this one while it runs.
const MOVE: &str = "Move";
/// The tag that ends a move.
const STOP: &str = "MoveStop";
/// The ability that cancels the abilities with a tag below [`MOVE`].
const ABILITY: &str = "MoveStopAbility";

pub struct Moves;

impl System for Moves {
    const READS: &'static [Access] = &[component(UNIT)];
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick) {
        for unit in tick.entities(UNIT) {
            // It has no cost, cooldown or tags, so only a controller without it refuses it.
            if tick.has_tag(unit, STOP)
                && tick.has_tag(unit, MOVE)
                && !tick.try_ability(unit, ABILITY, unit)
            {
                panic!(
                    "moves: entity {unit} has `{STOP}` and does a move, but can't stop it: \
                     grant `{ABILITY}` to its controller, as blocks/moves/KB.md says"
                );
            }
        }
    }
}
