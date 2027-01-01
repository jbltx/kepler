//! Moves the resource `drift.offset` each tick: by one, plus what each player pushes, minus what
//! each pulls. A test that counts the ticks sees whether the system ran.

#![no_std]

mod drift;

use drift::Drift;

kepler_sdk::script! {
    system "Drift" = Drift;
}
