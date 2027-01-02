---
default: minor
---

# Scene regions honour their tag filter

A scene region's `filter: {requireTags, excludeTags}` now loads, where it was refused before. A region counts an entity inside only if it has each required tag, or one below it, and none of the excluded ones, at that region's turn. Regions go in the scene's order, so a filter sees what an earlier region granted in the same update, and entries still come before exits. An entity that stops matching has left, and enters again once it matches.
