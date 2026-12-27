---
default: minor
---

# The hub's log can be read without a hub

`kepler_hub::Past` opens the log of a project, also while a hub runs there. It gives all entries, a value at any revision, the scripts of playtests, and what happened in workspaces. It changes nothing on the disk. A value that wasn't there says why: the document had no such value, it was removed, or the hub hadn't seen it yet.
