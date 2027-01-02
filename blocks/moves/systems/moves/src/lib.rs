//! The moves block: a unit with `moves_unit` that has `MoveStop` while it does a move stops it. The
//! moves themselves are UGAS abilities of the game. See the block's KB.md.

#![no_std]

mod moves;

use moves::Moves;

kepler_sdk::script! {
    system "Moves" = Moves;
}
