---
default: patch
---

# Agents edit YAML documents through the hub

The hub now reads and writes `.yaml` and `.yml` next to `.json`. An edit changes only its own lines of a file, so comments stay. A YAML file with several documents is an array of them.
