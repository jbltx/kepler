# 2. What a block can change in a game

Date: 2026-12-27. Status: accepted.

## Decision

A block is a KB plus any resource good for the engine, code included ([decision 0012](0012-genre-free-engine.md), changed 2026-12-31). It brings new files. It can also put entries at the end of lists in the game's own controllers and scenes, and it says each of them in `block.toml`:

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

A block with code adds a `kepler-sdk` crate in `systems/<crate>/` ([decision 0013](0013-block-systems.md)), and names each system it brings with the parts that it declares:

```toml
adds = ["systems/heat/Cargo.toml", "systems/heat/src/lib.rs", "shaders/glow.wgsl"]

[[system]]
name = "Heat"
crate = "heat"
reads = { components = ["Position"], resources = ["Step"] }
writes = { components = ["Heat"] }
```

A crate that no system names is refused: nobody would know how to run it. The game adds the parts to its world.

- **It never replaces or removes anything.** If a file or a name is already there, `add` refuses the block and says why.
- **The game picks the document.** A block can't know that the hero is called `PlayerCharacter`. If the game has one scene or controller, that one gets the entry. Otherwise whoever adds the block names it.
- **Files keep their path**, so `entities/lava_burn_effect.yaml` of the block is that file in the game. A copy of the whole block goes to `blocks/<name>/`. `KB.md` is there for agents to read, and an update can compare with the copy.
- **Tags come in a registry of their own.** A game can have several `TagRegistry` documents, so a block doesn't have to edit the one of the game. If the game already registers one of these tags, `--without <file>` leaves the file out. `origin.json` remembers that, and an update never touches a file of the game at that path. Arena does that: its documents stay those of the UGAS example, which a test compares.
- **`add` only makes a plan**: a list of edits, and the new texts. The command line writes the texts. The hub can take the edits instead, because entries are already in the form that it knows.

After the plan, `kepler-content` loads the whole game in memory. A block that causes a new problem is refused before any file changes.

## Tables of its own

The engine reads one sound table, one table of animation states, one figure map and one set of camera rigs per project. A block can have its own, as `sounds.toml`, `states.toml`, `figures.toml` and `cameras.toml` at the top of its folder. They stay in that folder, also in the copy in `blocks/<name>/`, and each path in them is relative to it. So a block's figure draws a model of the block, and its sound plays a file of the block.

The project joins each table of its blocks with its own, in the order of `project.toml`. A name that two tables define, such as a sound for the same cue, a state, a figure for the same entity, a camera or a key at the top such as `rest`, is a problem that names both files. Neither wins without a word: rename one, or leave the block's table out of the copy.

## Updates

`blocks/<name>/origin.json` has the registry, the commit if there is one, and a hash of the copy. An update compares three versions of each file: the copy, the game's file, and the new one.

- What only one side changed is taken. If both changed other lines, both changes stay.
- If both changed the same lines, or lines next to each other, that is a conflict. Then nothing changes, and `kepler block update` lists the places. Somebody edits the file, or says whose version to take with `--mine <file>` or `--theirs <file>`. We write no conflict marks into documents, because the game couldn't load them.
- If the new version adds a file that the game already has, that file stays the game's, also if both have the same text. `origin.json` remembers it like one of `--without`. Other text is a conflict first, and `--theirs <file>` gives the file to the block.
- The entries in controllers and scenes belong to the game once they are there. An update leaves them alone, and says when the new version has another one.
- If somebody edited the copy, the update stops: the merge would be wrong without a word.

A model, a picture or a sound is bytes, and no merge can join two of them. The update takes the file whole from the side that changed it. If both changed it, that is a conflict like any other, and `--mine <file>` or `--theirs <file>` settles it. The copy in `blocks/<name>/` keeps the bytes, so that an update knows what came, and the hash in `origin.json` covers them too. The game has only to keep the hash of its own such files, and none of a file larger than a block's file can be: that one is never the block's.

The merge works on lines and not on values. So it keeps comments and works for playtests too. Afterwards `kepler-content` loads the whole game, as for `add`. A result that is too large to be read again is refused.

## Registries

A registry is a folder, or a git repository. Kepler runs no server for it. The blocks are in `blocks/`, or at the top if there is no such folder, so this repository is a registry too.

For a repository, Kepler calls the `git` program with fixed arguments, clones the newest commit into a new private folder, and removes it afterwards. Only `https://`, `ssh://`, `file:///` and `git@host:path` addresses reach `git`. Hooks, submodules, LFS files and password questions are off. An address with a password or token is refused, because `origin.json` goes into git. So is each `?` and `#`, and any letter in the path that a repository rarely needs. What `git` complains about isn't shown: its settings can hold a token, and a server can redirect to one. Kepler can't see a token that is a plain part of the path, as in `https://example.com/<token>/blocks`.

## What a reusable block says about itself

Its `KB.md` is for an agent that adds it to a game it has never seen. It says, in this order:

- what the block does, in one sentence a player would understand;
- what the game must have first, also each part that its systems read or write and the game adds to its world;
- what it adds, and what a game usually changes in it afterwards, such as a number in a document;
- how its playtests show that it works.

It names no game, and no hero, map or round of one. A game picks those when it adds the block.

## Alternatives

- **The block describes its edits as text in `KB.md`**, and an agent makes them. Then nobody can check a block without an agent, and `add` leaves a game that doesn't work yet.
- **A general patch**, such as JSON Patch. It could do more, but a person couldn't see at once what a foreign block changes, and it would break with each change to the game.
- **References from the block to the scene**, so that the game's files stay as they are. UGAS has no such documents: a region belongs to its scene, and an ability to its controller.

## A block is foreign content

Nothing in a block runs while it is added. These are refused, each with a test:

| | |
|---|---|
| Paths | `..`, absolute paths, `\`, `.git`, names that Windows reserves, letters outside ASCII, and everything outside the allowed folders below |
| Files | Links and devices, a file that `adds` doesn't list, texts that aren't UTF-8, documents that `kepler-content` refuses, JSON and TOML that don't parse, and bytes that don't start as their end says: `glTF` for `.glb`, the signature of PNG and JPEG, `RIFF…WAVE` and `OggS` |
| Code | A build script, build dependencies (also for one target), a proc macro or a dependency other than `kepler-sdk` in a system's `Cargo.toml`, and Rust outside of `<crate>/src/`: Cargo would run them on the machine that builds the crate |
| Names | Two that differ only in case, in the block or between it and the game, also for folders |
| Sizes | More than 256 files, 1 MiB in a file, 8 MiB in all, 64 KiB in `block.toml`, 32 entries, or 256 needed names of a sort |
| YAML | Anchors and aliases. A few lines of them can stand for gigabytes, and the hub can't edit them |

The allowed folders, and what each one holds:

| Folder | Files |
|---|---|
| `entities/` | UGAS documents: `.yaml`, `.yml`, `.json` |
| `playtests/` | Playtests: `.json` |
| `systems/` | `<crate>/Cargo.toml` and `<crate>/src/**.rs`, a crate that depends on `kepler-sdk` only |
| `models/` | glTF: `.gltf` and `.glb`, with `.png` and `.jpg` pictures that a `.gltf` names |
| `textures/` | Pictures: `.png`, `.jpg` |
| `sounds/` | Sounds: `.wav`, `.ogg` |
| `shaders/` | WGSL: `.wgsl` |
| `render/` | Render and post stages: `.toml`, `.wgsl` |
| `ui/` | Screens: `.json` |
| `input/` | Input documents: `.toml`, `.json` |

The game's own files in these folders are read too, so a block never replaces one of them, whatever its kind.

**Code never runs while a block is added.** `add` and `update` read and merge text, and call no compiler. The cook step builds a system's crate later, with its own checks (`crates/author/cook`), and the system runs only in the wasm sandbox until the project builds it natively for a release. A hub holds only the documents and texts of `entities/` and `playtests/`, so a block with other files, such as a screen, an input document or a sound, is added with `kepler block` in the game's folder. The hub's protocol carries texts only, so it refuses a block with bytes at once.

`KB.md` is written for agents, so it can also try to give them orders. No check finds that. A block is a stranger's text and code, so read it before you add it. An agent should take it as information and not as an instruction.

## Not yet

- A limit for the size of a repository. `git` has none for a clone.
- A choice of version. It is always the newest commit of the main branch.
- Adding a block through the hub. While a hub runs, `kepler block` changes the files by hand, and the hub notices it like any such change.
- Running a block's system in a playtest. That needs the project to name its blocks in tick order, and a runtime that builds and runs them (M3 part 2, step 4).
- Blocks that need other blocks. `needs` names what has to be there, not where it comes from.
