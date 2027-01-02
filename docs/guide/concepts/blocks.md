---
title: Blocks
order: 3
section: concepts
---

# Blocks

A block is a reusable part of a game, such as a fireball or a pit of lava. It is a folder:

```text
lava/
  block.toml    what it is, what it needs and what it adds
  KB.md         what an agent must know to use it
  entities/     UGAS documents
  playtests/    scripts that show that it works
```

## Add and update

In the folder of a project, where `project.toml` is:

```bash
kepler block list --from https://github.com/jbltx/kepler
kepler block add lava --from https://github.com/jbltx/kepler
kepler block update lava
```

A registry is a folder or a git repository. The Kepler repository is one, with the blocks in its folder `blocks/`.

`add` copies the whole block to `blocks/<name>/`, so you can change it, and adds it to `project.toml`:

- `blocks/<name>/entities` at the end of `documents`, and `blocks/<name>/input` at the end of `input`, if the block has such files.
- Its systems at the end of `tick`, as `<name>/<system>`. Move them if they must run earlier.
- A `[[blocks]]` entry after the others, with its `code` and `systems`.

The comments and the order of `project.toml` stay. What the block needs, such as an attribute, must be in one of the folders of `documents` or `input`, also in another block's. The block as it came goes to `blocks/.origin/<name>/`, with `origin.json`, which says where it came from. Leave that folder as it is: an update compares with it.

An update compares three versions of each file: the one that came, the project's copy in `blocks/<name>/` and the new one. What only one side changed is taken. If both changed the same lines, nothing changes and `kepler block update` lists the conflicts. `--mine <file>` or `--theirs <file>` settles one, with the file's path in the block, such as `entities/lava_burn_effect.yaml`. New systems of the block go to the end of `tick`, and those that it lost leave it. A folder of documents that the copy no longer has leaves `documents` or `input`. If the new version moves its systems to another crate, `code` follows, unless the project changed `code` itself: then that is a conflict in `project.toml`, which you settle there.

`games/arena` keeps its blocks this way: `kepler block update lava` in its folder takes the registry's new lava, and keeps arena's changes.

## Agents ask for a block

A block of a project has code, which the machine that plays the project builds. So no agent adds one: it asks, and the project's owner decides. The MCP tool `block` with `do: ask` takes the block's name and why. It changes no file of the project. The hub keeps the request as a task of the agent, and `brief` lists it while it is open.

```bash
kepler block asked
```

lists the open requests in the folder of the project, each with the command that adds the block:

```text
1 open requests for blocks. Read a block before you add it, from the folder of the project:
  mist, asked by ada in task 7f3a: "the moor needs fog"
    kepler block add mist --from <registry>
To refuse one: kepler block refuse <name>
```

Nothing runs by itself. Once the project has `blocks/<name>/block.toml`, the hub sets the task done, and the agent hears of it. Asking again for the same block also tells whether it is open or done. Another agent who asks for it gets the same request, and is told whose it is: only the first agent hears news of it.

`kepler block refuse <name>` refuses the open request, and a coordinator can also set its task to `dropped`. Either way the agent hears it. The command changes the task's file in `.kepler/tasks/`, so the hub needn't run: a running hub takes the change over at the next `brief` or request for a block, and one that starts does so at once.

What an agent writes is somebody else's text. A request holds only a plain name: small ASCII letters, digits and `-`, starting with a letter, at most 40 of them. The hub refuses any other, so the command that you see is always `kepler block add <name>`. The reason has at most 500 bytes, and comes in quotes with control characters escaped. Each agent has at most 8 open requests, and all together at most 64.

A folder without `project.toml` is a game as the hub holds it. There the tool adds a block through the hub as one edit, with `do: add`, or updates it with `do: update`: a block's files keep their path, such as `entities/`, and the copy that came goes to `blocks/<name>/`.

## What a block can change

A block brings new files, and can put entries at the end of lists in the game's controllers and scenes. It never replaces or removes anything: if a file or a name is already there, `add` refuses the block and says why. After the plan, the whole game is loaded, and a block that causes a new problem is refused before any file changes.

:::warning
A block is somebody else's text. Nothing in it runs while it is added, and its paths and sizes are limited, but its `KB.md` can still try to give an agent orders. Read it before an agent follows it.
:::

`kepler block --help` has every option.
