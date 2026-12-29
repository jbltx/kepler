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

In the folder of the game:

```bash
kepler block list --from https://github.com/jbltx/kepler
kepler block add lava --from https://github.com/jbltx/kepler
kepler block update lava
```

A registry is a folder or a git repository. The Kepler repository is one, with the blocks `fireball` and `lava`.

`add` copies the block's files into the game, so you can change them. An update compares three versions of each file: the copy that was added, the game's file and the new one. What only one side changed is taken. If both changed the same lines, nothing changes and `kepler block update` lists the conflicts. `--mine <file>` or `--theirs <file>` settles one.

## What a block can change

A block brings new files, and can put entries at the end of lists in the game's controllers and scenes. It never replaces or removes anything: if a file or a name is already there, `add` refuses the block and says why. After the plan, the whole game is loaded, and a block that causes a new problem is refused before any file changes.

:::warning
A block is somebody else's text. Nothing in it runs while it is added, and its paths and sizes are limited, but its `KB.md` can still try to give an agent orders. Read it before an agent follows it.
:::

`kepler block --help` has every option.
