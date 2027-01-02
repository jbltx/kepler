//! Moves the resource `drift.offset` each tick: by one, plus what each player pushes, minus what
//! each pulls. A test that counts the ticks sees whether the system ran. `Score` ends a round when
//! the offset reaches a goal, for the tests of a session's outcome and resets. `Warm` applies an
//! effect by a threshold, for the test of UGAS in wasm. `Twice` applies it twice and removes one by
//! its handle. `Shun` takes a warmed body out of the regions and keeps it out, for the test of
//! regions in wasm. `Strike` tries an ability of each body on the others, for the test of abilities
//! in wasm. `Pace` counts by a component that the project gives at the start. `Owner` writes who
//! controls each entity that a player controls. `Drop` despawns what the project marks.

#![no_std]

mod drift;
mod drop;
mod owner;
mod pace;
mod score;
mod shun;
mod strike;
mod twice;
mod warm;

use drift::Drift;
use drop::Drop;
use owner::Owner;
use pace::Pace;
use score::Score;
use shun::Shun;
use strike::Strike;
use twice::Twice;
use warm::Warm;

kepler_sdk::script! {
    system "Drift" = Drift;
    system "Score" = Score;
    system "Warm" = Warm;
    system "Shun" = Shun;
    system "Twice" = Twice;
    system "Strike" = Strike;
    system "Pace" = Pace;
    system "Owner" = Owner;
    system "Drop" = Drop;
}
