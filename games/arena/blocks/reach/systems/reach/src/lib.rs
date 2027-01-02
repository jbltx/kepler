//! The reach block: an agent that is within reach of somebody, by the chase block's
//! `chase_reached`, tries its `ReachAbility` on them. See the block's KB.md.

#![no_std]

mod reach;

use reach::Reach;

kepler_sdk::script! {
    system "Reach" = Reach;
}
