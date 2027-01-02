# 13. Block systems: game logic that runs each tick over the parts it declares

Date: 2026-12-31. Status: accepted.

## Context

[Decision 0012](0012-genre-free-engine.md) moves game logic out of the engine and into blocks. The owner chose that a block's code is Rust written against `kepler-sdk`, run natively or as sandboxed wasm. The SDK had two kinds of script, an `ExecCalc` and a `Task`. Neither runs each tick over the world, which most game logic does.

## Decision

The SDK has a third kind of script: a **system**.

- **When it runs.** Once per tick, when the game calls `Script::run_system`. The game calls its systems in the order of its project. The engine adds no order of its own.
- **What it may touch.** Only the parts of the world that it declares, by name: `READS` and `WRITES`, each a list of components and resources. A part that it writes, it may also read. It may add and remove the components that it writes, and spawn and despawn entities. It may read the action values of the tick for each player, and draw from the stream for systems that the game keeps in its world. Nothing else: no clock, file or other script.
- **Bodies and space.** A system may also ask where the body of an entity is and how fast it moves, what touches a sphere, a box or a cone, what a ray meets, and whether one body sees another. It declares nothing for that: the engine holds the bodies, and the game answers through `SystemHost::space`. All questions cross as one import, `ask`, which costs like a read: what it hands over and what it gets back. It may also set a body's pose and velocity, through the same import, with no answer. A question about an entity without a body fails with `NoBody`, and so does a setter. Setting the velocity of a static body fails. A failed system undoes what it set, like the rest of the world.
- **Attributes, tags and effects.** A system may read the Current and Base Value of an entity's attribute and how often it has a tag, apply or remove an effect by name, and grant or revoke a tag. It declares nothing for that either. All cross as one import, `gameplay`, which costs like a read, and the game answers through `SystemHost::play`. The runtime goes through the UGAS runtime, as a region does, so prediction, cues and replays see each change as any other effect, and a system never writes a UGAS part. A granted tag comes from an infinite effect that the runtime makes for each tag that the game's effects grant. An effect, attribute or tag that the game lacks, or an entity without a controller, fails the system.
- **Who controls what.** A system may read each entity that a player controls, with that player, through the import `controlled`, which costs like a read. The game answers through `SystemHost::controlled`. The runtime answers by the rule of its input and cameras, from the seats in the world, so a rollback or a restore changes the answer with them.
- **What a part holds.** A list of numbers per entity for a component, and one list for a resource. In the world, they are the ECS parts `Table` and `Values` of `kepler-script`, which a game adds under the names that its systems use. So snapshots and state hashes hold them like any other part.
- **How access is checked.** Twice. The SDK finds each name among the declared parts before it calls the engine, and fails with `Undeclared` or `ReadOnly`. The engine checks again, by the number of the part, so that hand-written wasm can't get around the SDK. Before a call, the engine refuses a system whose parts the world lacks.
- **A failure changes nothing.** The engine saves the world before each system and loads it again if the system panics, writes a NaN or an infinity, or breaks a rule. The random stream also goes back. The error names the system.
- **One source, two builds.** The host functions join the others of `kepler_sdk::abi::Host`, as wasm imports of the module `kepler`. wasmtime and the browser get them from the same list, so the three runs share every check, every error and the cost of every byte that crosses: what a system reads costs its length and 64 more, as a text does. In wasm, the fuel and the depth of calls are limited as for the other scripts. The test `sdk/tests/web.rs` runs `sdk/examples/motion` natively, in wasmtime and in node for 3000 ticks, and compares every state hash.
- **The host API is general.** Queries over components, values as numbers, entities as numbers. Nothing in it is about one game.

The new imports and kinds of declaration are additions: an older script still loads, and a newer one in an older engine fails to load with a clear error. So the interface keeps version 1.

## Why

- Declared parts let the engine refuse what a block shouldn't touch, and later order systems or run them apart without a guess.
- Lists of numbers cross the wasm boundary without a schema, and keep the bits equal on every platform. A typed layer can come on top in the SDK without a change to the interface.
- A save before each system is the simplest way to undo everything, entities included. It costs a save of the world per system and tick.

## Consequences

- A game that runs systems adds a `Table` or `Values` to its world for each part that they name.
- Follow-ups: save only the declared parts instead of the whole world; let the cook step build system crates and read the order from the project.
