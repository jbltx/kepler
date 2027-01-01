//! Moves the resource `drift.offset` each tick: by one, plus what each player pushes, minus what
//! each pulls. A test that counts the ticks sees whether the system ran. `Score` ends a round when
//! the offset reaches a goal, for the tests of a session's outcome and resets.

#![no_std]

mod drift;
mod score;

use drift::Drift;
use score::Score;

kepler_sdk::script! {
    system "Drift" = Drift;
    system "Score" = Score;
}
