---
default: patch
---

# `audit` reads `2026-level.json#/damage` as a path, and `path:` asks for an exact path

A target that starts with a year and a hyphen but is no time is read as a path when it can be one. Write `path:` before a path to read all of it as the path, with no revision: `path:effects/burn.json#/damage@12` is the key `damage@12`. This works the same in `kepler audit` and in the MCP tool.
