//! The walk block: a player walks a unit with two axis actions, forward and right, at the speed of
//! one of its attributes. See the block's KB.md.

#![no_std]

mod walk;

use walk::Walk;

kepler_sdk::script! {
    system "Walk" = Walk;
}
