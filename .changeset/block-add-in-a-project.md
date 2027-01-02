---
default: minor
---

# `kepler block add` puts a block in the project's `blocks/<name>/`

In a folder with `project.toml`, `kepler block add` copies the whole block to `blocks/<name>/` and adds it to `project.toml`: its `entities/` and `input/` folders, its systems at the end of `tick`, and its `[[blocks]]` entry after the others. Comments and the order of the file stay. The block as it came goes to `blocks/.origin/<name>/`, with `origin.json`.

`kepler block update` merges the new version into `blocks/<name>/`, keeps what the project changed there, and lists the clashes. `--mine` and `--theirs` take a path in the block, such as `entities/heat.yaml`. New systems of the block join `tick`, and those that it lost leave it. So do its folders of documents, and its `code` follows its crate unless the project changed it, which is a conflict.

The MCP tool `block` refuses a project and says to run `kepler block` in its folder: the hub can't hold TOML files yet. A folder without `project.toml` keeps the old way.
