---
default: minor
---

# `kepler block` adds and updates blocks

`kepler block list`, `add` and `update` take blocks from a folder or a git repository. An update is a three-way merge: it keeps what the game changed, and lists conflicts without changing anything. The game remembers in `blocks/<name>/` where a block came from.
