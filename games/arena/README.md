# Arena

A small game: a hero who walks and casts, two goblins who see, chase and claw, and a pit of lava, in rounds. It is a [project](../../docs/guide/concepts/projects.md) with no Rust of its own: `project.toml` names its documents, its blocks and its look.

- `blocks/` are copies of [the blocks](../../blocks): chase, fireball, lava, minds, perception, reach, rounds and walk. Arena changed a few lines, each with a comment that starts with "Arena's change": who is down doesn't walk, who stands up gets Mana back, and the cast and the lava have a sound. Rounds comes without its attribute set, as `Health` and `StandUpDelay` are in `entities/vital_stats_attribute_set.yaml`. The script crates have names of their own, such as `kepler-arena-block-chase`, as the workspace also has the originals.
- `entities/` has what is arena's own: who takes part, the scene, and what a claw does. `starts` in `project.toml` puts each on a side and a team, with its lives and where it stands up.
- `input/` has the hero's actions and keys: W A S D walk, the left mouse button casts, R starts the next round.
- The first who joins plays the hero. The next two may decide for a goblin each. Everybody else watches.
- `ui/`, `render/`, `sounds.toml`, `states.toml`, `figures.toml`, `cameras.toml`, `models/` and `sounds/` are the look and the sound.
- `playtests/` are scripts of input actions, with what each must give. `cargo test -p kepler-arena --test project` plays them through `kepler-runtime`, with the blocks as native code and cooked to wasm.

Two playtests, `rounds-goblin-goes-down` and `rounds-won`, stop holding halfway: the fireball picks the nearest goblin, also one that is down. The test knows where, and fails once they hold.

## The game before the blocks

`src/`, `build.rs`, `examples/`, the other files of `tests/` and `legacy/` are the same game written in Rust, as the crate `kepler-arena`. Some of `apps/` and `gates/scenes` still use it. They go once nobody does. `legacy/` has its documents, screens and playtests with keys, [the demo](legacy/DEMO.md) and the setup of its hub.

Its `legacy/entities/` and `legacy/playtests/` are those of `packages/js/games/arena` in [jbltx/UGAS](https://github.com/jbltx/UGAS) at 1.0.0-draft.37. Only the `expect` steps, the files `rounds_*` and `goblin_*`, and the playtests of rounds and goblins are ours. MIT, see [LICENSE](../../gates/ugas/LICENSE).
