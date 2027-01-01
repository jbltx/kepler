//! Players drive bodies with the actions `MoveX` and `MoveZ`, and other bodies roll toward the
//! nearest driven one. Each body's attributes of `SeekSet` say which it is. See the block's `KB.md`.

#![no_std]

mod drive;
mod seek;

use drive::Drive;
use seek::Seek;

use kepler_sdk::Tick;
use kepler_sdk::prelude::Vec;

/// How far from the origin the systems look for bodies, in metres.
const FAR: f64 = 1000.0;

/// Each body near enough to the origin, the lowest entity first.
fn bodies(tick: &Tick) -> Vec<u64> {
    tick.overlap_sphere([0.0; 3], FAR)
}

kepler_sdk::script! {
    system "Drive" = Drive;
    system "Seek" = Seek;
}
