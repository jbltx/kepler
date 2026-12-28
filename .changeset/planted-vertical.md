---
default: patch
---

# A planted foot that lifts counts as a miss

`Model::measure` now counts a planted foot that rises, not only one that slides. It measures each window to its exact ends, so a short window is never skipped. A marker file with a window that ends before it starts, or goes past its clip, is refused with the marker's name.
