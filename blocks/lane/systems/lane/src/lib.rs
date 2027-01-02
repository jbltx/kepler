//! The lane block: a player walks a unit to both sides of a line and jumps, and the unit faces
//! another one. See the block's KB.md.

#![no_std]

mod lane;

use lane::Lane;

kepler_sdk::script! {
    system "Lane" = Lane;
}
