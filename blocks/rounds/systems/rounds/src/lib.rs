//! The rounds block: units of teams go down when their Health reaches 0, stand up again while they
//! have lives, and a round ends once one team or none is left. A player starts the next round. See
//! the block's KB.md.

#![no_std]

mod rounds;

use rounds::Rounds;

kepler_sdk::script! {
    system "Rounds" = Rounds;
}
