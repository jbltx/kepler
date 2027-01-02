# Arena

A small game: a hero who walks and casts, two goblins who see, chase and claw, and a pit of lava, in rounds. It is a [project](../../docs/guide/concepts/projects.md) with no Rust of its own: `project.toml` names its documents, its blocks and its look.

- `blocks/` are copies of [the blocks](../../blocks): chase, fireball, lava, minds, perception, reach, rounds and walk. Arena changed a few lines, each with a comment that starts with "Arena's change": who is down doesn't walk, who stands up gets Mana back, a fireball leaves who is down alone, and the cast and the lava have a sound. Rounds comes without its attribute set, as `Health` and `StandUpDelay` are in `entities/vital_stats_attribute_set.yaml`. The script crates have names of their own, such as `kepler-arena-block-chase`, as the workspace also has the originals. `blocks/.origin/` holds each block as it came, so `kepler block update lava` in this folder merges a new version of the registry into the copy and keeps arena's changes. Leave those files as they are.
- `entities/` has what is arena's own: who takes part, the scene, and what a claw does. `starts` in `project.toml` puts each on a side and a team, with its lives and where it stands up.
- `input/` has the hero's actions and keys: W A S D walk, the left mouse button casts, R starts the next round.
- The first who joins plays the hero. The next two may decide for a goblin each. Everybody else watches.
- `ui/`, `render/`, `sounds.toml`, `states.toml`, `figures.toml`, `cameras.toml`, `models/` and `sounds/` are the look and the sound.
- `playtests/` are scripts of input actions, with what each must give. `kepler play games/arena` plays each one and checks its `expect` steps, with the blocks cooked to wasm. `cargo test -p kepler-arena --test project` plays them through `kepler-runtime` too, with the blocks as native code and cooked to wasm, to the same state hashes.

## Tests

The crate `kepler-arena` holds only the tests, in `tests/`. `cargo test -p kepler-arena --test project` plays the playtests, and `--test marks` holds the markers of its models to their limits, as `cargo xtask anim` measures them.

Some of its documents started as those of `packages/js/games/arena` in [jbltx/UGAS](https://github.com/jbltx/UGAS) at 1.0.0-draft.37. MIT, see [LICENSE](../../gates/ugas/LICENSE).
