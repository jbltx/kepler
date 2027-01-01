//! The minds block: a player or a session drives a unit by decisions that hold for a while, and
//! makes it say lines. See the block's KB.md.

#![no_std]

mod mind;

use mind::Mind;

kepler_sdk::script! {
    system "Mind" = Mind;
}
