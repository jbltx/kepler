# Arena

A small game: a hero who walks, two goblins, a fireball and lava. This crate is its simulation, without a picture or a window. `src/lib.rs` has an example and the order of a tick.

- `entities/` are the UGAS documents of the game, and `playtests/` are scripts with keys to press. `cargo test -p kepler-arena` runs them.
- An `expect` step in a playtest says what the game must give at that moment. `kepler hub` checks them before each merge. Change one together with the value that it follows from.
- Both folders are those of `packages/js/games/arena` in [jbltx/UGAS](https://github.com/jbltx/UGAS) at 1.0.0-draft.37. Only the `expect` steps, the files `entities/rounds_*` and the playtests of rounds are ours. MIT, see [LICENSE](../../gates/ugas/LICENSE). For a new version, copy the folders again and keep what is ours. The tests of `kepler-content` read them too.
- `entities/rounds_*` have the rules of a round, as documents of UGAS. UGAS has none for these rules, so arena finds them by the tags that they grant: who has no Health left gets the effect that grants `State.Dead`, and falls as a ragdoll. The Base Values of the controller `Round`, which no scene places, say how often the hero can go down (`Lives`) and how long it lies there each time (`RespawnSeconds`). It stands up at the spawn point with `Spawn.Player`.
- The fireball and the lava are [blocks](../../blocks), and `blocks/` has them as they came. `kepler block update fireball` in this folder gets a newer version and keeps the changes of arena. Arena leaves out their tag files, because `tag_registry.yaml` already has those tags.
- A new file in `entities/` is in the next build, also in the one for browsers: `build.rs` puts the whole folder into the program. It refuses a link and a file that isn't a document.
- `ui/` holds the screens: the HUD, the end of a round and the keys. `kepler-player` draws them. A text shows values such as `{health}`, and `SCREEN_NUMBERS` and `SCREEN_FLAGS` in `src/lib.rs` list those that it may use. They are documents, so agents change them through the hub like the others. `build.rs` puts this folder into the program too.
- `kepler hub serve` in this folder lets agents change the game together. `.kepler/hub.json` says who may join, and [DEMO.md](DEMO.md) shows two Claude sessions doing it.
