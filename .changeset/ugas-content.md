---
default: minor
---

# Checks and normalizes UGAS documents

The new crate `kepler-content` reads UGAS documents in YAML or JSON. `check` gives the long form of each valid document, or a list of everything that is wrong: which document, where in it, and what is allowed there. It also reads spellings that authors often guess, such as `op` for `operation`, and says what to write instead. `check_folder` does this for a folder.

It checks one document at a time. A name that no other document defines isn't found yet.
