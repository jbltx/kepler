---
default: minor
---

# Blocks: reusable parts of a game

`kepler-blocks` reads a block, which is a folder with `block.toml`, `KB.md`, documents and playtests, and plans what it changes in a game. A block brings new files and can add entries to the lists of a controller or a scene. It can't replace anything, and nothing in it runs. The [decision](https://github.com/jbltx/kepler/blob/main/docs/decisions/0002-blocks.md) says what is refused.
