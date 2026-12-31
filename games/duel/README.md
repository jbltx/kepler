# Duel

A small fighting sample: two fighters on a line who walk, jump, strike light or heavy, and block. A hit takes health, a blocked one only a little. The first to win two rounds wins the match. This crate is its simulation, without a picture or a window, played peer to peer through `kepler-rollback`.

- `entities/duel_rules.json` holds the numbers of the game: health, speeds, and the frames, reach and damage of each attack. A change there is in the next build.
- `playtests/` are scripts of pads to hold, with `expect` steps that say what the game must give then. `cargo test -p kepler-duel` runs them.
- `tests/rollback.rs` plays a whole match between two peers over `kepler-netsim` at 100 ms, and replays the journal of each peer.
- All state is integers, in thousandths of a metre and in ticks of 1/60 s, so every platform gives the same bits.
