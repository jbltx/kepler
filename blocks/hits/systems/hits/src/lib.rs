//! The hits block: shapes that go along with a unit touch others while its move is active, and each
//! one they touch takes an effect of the game once for each move. See the block's KB.md.

#![no_std]

mod hits;

use hits::Hits;

kepler_sdk::script! {
    system "Hits" = Hits;
}
