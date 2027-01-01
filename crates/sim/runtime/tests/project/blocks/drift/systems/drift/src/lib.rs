//! Moves the resource `drift.offset` each tick: by one, plus what each player pushes, minus what
//! each pulls. A test that counts the ticks sees whether the system ran. `Score` ends a round when
//! the offset reaches a goal, for the tests of a session's outcome and resets. `Warm` applies an
//! effect by a threshold, for the test of UGAS in wasm. `Shun` takes a warmed body out of the
//! regions and keeps it out, for the test of regions in wasm.

#![no_std]

mod drift;
mod score;
mod shun;
mod warm;

use drift::Drift;
use score::Score;
use shun::Shun;
use warm::Warm;

kepler_sdk::script! {
    system "Drift" = Drift;
    system "Score" = Score;
    system "Warm" = Warm;
    system "Shun" = Shun;
}
