//! The perception block: each observer sees those of another side within its range and cone, and in
//! sight, and holds one effect for each. See the block's KB.md.

#![no_std]

mod perception;

use perception::Perception;

kepler_sdk::script! {
    system "Perception" = Perception;
}
