//! The chase block: each agent with `chase_targets` walks towards the nearest living one of them,
//! and stops within its reach. See the block's KB.md.

#![no_std]

mod chase;

use chase::Chase;

kepler_sdk::script! {
    system "Chase" = Chase;
}
