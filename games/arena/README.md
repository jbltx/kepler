# Arena

A small game: a hero who walks, two goblins, a fireball and lava. This crate is its simulation, without a picture or a window. `src/lib.rs` has an example and the order of a tick.

- `entities/` are the UGAS documents of the game, and `playtests/` are scripts with keys to press. `cargo test -p kepler-arena` runs them.
- Both folders are those of `packages/js/games/arena` in [jbltx/UGAS](https://github.com/jbltx/UGAS) at 1.0.0-draft.37, unchanged. MIT, see [LICENSE](../../gates/ugas/LICENSE). Don't edit these files: copy the folders again for a new version. The tests of `kepler-content` read them too.
- A new file in `entities/` also goes into `DOCUMENTS` in `src/setup.rs`, for browsers. A test checks that.
