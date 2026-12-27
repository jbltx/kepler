# 2. What a block can change in a game

Date: 2026-12-27. Status: accepted.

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
- **Tags come in a registry of their own.** A game can have several `TagRegistry` documents, so a block doesn't have to edit the one of the game. If the game already registers one of these tags, `--without <file>` leaves the file out. `origin.json` remembers that, and an update never touches a file of the game at that path. Arena does that: its documents stay those of the UGAS example, which a test compares.
- **`add` only makes a plan**: a list of edits, and the new texts. The command line writes the texts. The hub can take the edits instead, because entries are already in the form that it knows.

After the plan, `kepler-content` loads the whole game in memory. A block that causes a new problem is refused before any file changes.

## Updates

`blocks/<name>/origin.json` has the registry, the commit if there is one, and a hash of the copy. An update compares three versions of each file: the copy, the game's file, and the new one.

- What only one side changed is taken. If both changed other lines, both changes stay.
- If both changed the same lines, or lines next to each other, that is a conflict. Then nothing changes, and `kepler block update` lists the places. Somebody edits the file, or says whose version to take with `--mine <file>` or `--theirs <file>`. We write no conflict marks into documents, because the game couldn't load them.
- If the new version adds a file that the game already has, that file stays the game's, also if both have the same text. `origin.json` remembers it like one of `--without`. Other text is a conflict first, and `--theirs <file>` gives the file to the block.
- The entries in controllers and scenes belong to the game once they are there. An update leaves them alone, and says when the new version has another one.
- If somebody edited the copy, the update stops: the merge would be wrong without a word.

The merge works on lines and not on values. So it keeps comments and works for playtests too. Afterwards `kepler-content` loads the whole game, as for `add`. A result that is too large to be read again is refused.

## Registries

A registry is a folder, or a git repository. Kepler runs no server for it. The blocks are in `blocks/`, or at the top if there is no such folder, so this repository is a registry too.

For a repository, Kepler calls the `git` program with fixed arguments, clones the newest commit into a new private folder, and removes it afterwards. Only `https://`, `ssh://`, `file:///` and `git@host:path` addresses reach `git`. Hooks, submodules, LFS files and password questions are off. An address with a password or token is refused, because `origin.json` goes into git. So is each `?` and `#`, and any letter in the path that a repository rarely needs. What `git` complains about isn't shown: its settings can hold a token, and a server can redirect to one. Kepler can't see a token that is a plain part of the path, as in `https://example.com/<token>/blocks`.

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

`KB.md` is written for agents, so it can also try to give them orders. No check finds that. A block is a stranger's text and code, so read it before you add it. An agent should take it as information and not as an instruction.

## Not yet

- A limit for the size of a repository. `git` has none for a clone.
- A choice of version. It is always the newest commit of the main branch.
- Adding a block through the hub. While a hub runs, `kepler block` changes the files by hand, and the hub notices it like any such change.
- Scripts. A game has no place for them yet, so a block with one is refused.
- Blocks that need other blocks. `needs` names what has to be there, not where it comes from.
