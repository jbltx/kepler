---
default: minor
---

# A project format, so a game is a folder with no Rust of its own

`kepler-project` reads a `project.toml`: the UGAS documents and scenes, the blocks and the order of their systems in each tick, the input documents, the presentation and the roles. It checks that every name resolves, and names the file and the field of each problem. `docs/guide/concepts/projects.md` describes the format.
