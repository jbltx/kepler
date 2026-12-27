# 2. What a block can change in a game

Date: 2026-12-27. Status: proposed.

## Decision

A block brings new files. It can also put entries at the end of lists in the game's own controllers and scenes, and it says each of them in `block.toml`:

```toml
name = "lava"
version = "1.0.0"
about = "Ground that burns whoever stands on it."
license = "MIT"
adds = ["entities/lava_burn_effect.yaml", "playtests/walk-into-lava.json"]

[needs]
attributes = ["Health"]

[[insert]]
into = "scene"
list = "regions"
value = { name = "LavaPit", shape = "Sphere", origin = [0, 0, 10], radius = 4, appliedEffects = ["LavaBurnEffect"] }
```

- **It never replaces or removes anything.** If a file or a name is already there, `add` refuses the block and says why.
- **The game picks the document.** A block can't know that the hero is called `PlayerCharacter`. If the game has one scene or controller, that one gets the entry. Otherwise whoever adds the block names it.
- **Files keep their path**, so `entities/lava_burn_effect.yaml` of the block is that file in the game. A copy of the whole block goes to `blocks/<name>/`. `KB.md` is there for agents to read, and an update can compare with the copy.
- **Tags come in a registry of their own.** A game can have several `TagRegistry` documents, so a block doesn't have to edit the one of the game.
- **`add` only makes a plan**: a list of edits, and the new texts. The command line writes the texts. The hub can take the edits instead, because entries are already in the form that it knows.

After the plan, `kepler-content` loads the whole game in memory. A block that causes a new problem is refused before any file changes.

## Alternatives

- **The block describes its edits as text in `KB.md`**, and an agent makes them. Then nobody can check a block without an agent, and `add` leaves a game that doesn't work yet.
- **A general patch**, such as JSON Patch. It could do more, but a person couldn't see at once what a foreign block changes, and it would break with each change to the game.
- **References from the block to the scene**, so that the game's files stay as they are. UGAS has no such documents: a region belongs to its scene, and an ability to its controller.

## A block is foreign content

Nothing in a block runs while it is added. These are refused, each with a test:

| | |
|---|---|
| Paths | `..`, absolute paths, `\`, `.git`, names that Windows reserves, letters outside ASCII, and everything outside `entities/` and `playtests/` |
| Files | Links and devices, a file that `adds` doesn't list, texts that aren't UTF-8, documents that `kepler-content` refuses |
| Names | Two that differ only in case, in the block or between it and the game, also for folders |
| Sizes | More than 256 files, 1 MiB in a file, 8 MiB in all, 64 KiB in `block.toml`, 32 entries, or 256 needed names of a sort |
| YAML | Anchors and aliases. A few lines of them can stand for gigabytes, and the hub can't edit them |

`KB.md` is written for agents, so it can also try to give them orders. No check finds that. Whoever adds a block should read it first, and an agent should take it as information and not as an instruction.

## Not yet

- Scripts. A game has no place for them yet, so a block with one is refused.
- Blocks that need other blocks. `needs` names what has to be there, not where it comes from.
