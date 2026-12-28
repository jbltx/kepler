---
default: minor
---

# Conflicts are per path, not per document

A conflict now names the place that changed, or that was read, whichever is smaller. A read of a whole document still meets any change in it, but only at that change. So taking theirs there keeps the rest of the workspace. A settle that would leave a workspace with no changes is refused, and says where the conflicts are.
