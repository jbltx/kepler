# The demo of M1

Two Claude sessions change arena at the same time through the hub. One makes the fireball stronger, the other adds lava. Both change the goblin's Health, so they conflict on purpose. They settle it and both changes merge. Then you play the result natively and in a browser, and a replay gives the same state hash on both.

`cargo test -p kepler --test demo` does all of this with scripted agents. It is the proof in CI.

## Before you start

1. Work on a branch of your own. The hub writes into `games/arena/` itself: `git switch -c demo`.
2. Put `kepler` in your `PATH`: `cargo install --locked --path apps/kepler`.
3. For the browser: `cargo xtask tools` once, and Node.

## 1. Start the hub

In a terminal, leave it open:

```bash
cd games/arena
kepler hub serve
```

`.kepler/hub.json` lets in `fire` and `lava`, who author, and `watch`, who only reads.

## 2. Start the two sessions

Each one in a terminal of its own, in `games/arena`. Each gets the hub as tools under its own name:

```bash
claude --mcp-config '{"mcpServers":{"kepler":{"command":"kepler","args":["mcp","--as","fire"]}}}'
claude --mcp-config '{"mcpServers":{"kepler":{"command":"kepler","args":["mcp","--as","lava"]}}}'
```

Give each its prompt, at about the same time. The conflict only happens if both fork before the first one merges.

**Fire:**

> You are `fire`. Use only the `kepler` tools, not the files. Call `start`, then fork a workspace at once. Make the fireball stronger, so that goblin-1 takes two of them: 40 damage at level 1 in `entities/damage_by_level_curve.yaml`, and Health 70 for goblin-1 in `entities/arena_scene.yaml`. Check it with `playtest`. Then submit. If arena's playtests expect the old numbers, change them in the same workspace. If a submit conflicts, read who changed what and why, settle it, and submit again.

**Lava:**

> You are `lava`. Use only the `kepler` tools, not the files. Call `start`, then fork a workspace at once. Add a second lava region on the left of `entities/arena_scene.yaml`: a sphere at (-8, 0, 0) with radius 3, which applies `LavaBurnEffect` and grants `Zone.Hazard.Fire`. Also give goblin-1 Health 100, so that it lasts. Check with `playtest` that the hero burns when he holds `Key.A` for 1.5 seconds. Then submit. If a submit conflicts, read who changed what and why, settle it, and submit again. Don't add files to `entities/`: the browser build lists them.

## 3. What to watch

- One submit merges. The other gets a conflict on goblin-1's Health, with who changed it and why.
- A submit runs arena's playtests first. A playtest that expects the old numbers stops it, and says which `expect` and the value of now.
- The second agent settles it and submits again. Then both changes are in.

The log has all of it. In a fourth terminal:

```bash
cd games/arena
kepler hub open --as watch --role reviewer "watch the demo"
echo '{"type":"log","after":0,"limit":200}' | kepler hub call --as watch --text
```

When both are done, `git diff` shows only the lines that the agents changed.

## 4. Play the result

The players build the documents in, so build them again after the merge. From the root of the repo:

```bash
cargo run --release -p kepler-player -- --replay native.replay
```

Walk left into the new lava with A, and cast at a goblin with a left click. Close the window: that writes `native.replay`.

In a browser, with WebGPU:

```bash
node apps/player/web/run.mjs
```

Open http://localhost:8114 and play there too.

## 5. Compare the hashes

Drop `native.replay` on the browser page. It plays the run again as wasm and shows `the run is the same: ... state hash <hash> at the end`. Natively:

```bash
cargo run --release -p kepler -- replay check native.replay
```

It shows the same line with the same hash.

The other way: press V in the browser. That saves `arena.replay`. Check it natively with `kepler replay check`, and drop it on the page. Both show the same hash.

`node apps/player/web/run.mjs check` does both ways without a GPU, on the built-in run.

## Start again

Stop the hub. `git restore games/arena` undoes the agents' changes, and `rm -r games/arena/.kepler/local` removes the hub's log and workspaces.
