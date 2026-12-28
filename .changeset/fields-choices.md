---
default: patch
---

# `fields` shows choices, conditions and scalar types

The `fields` tool of `kepler` now lists the rules that tie fields together, such as `halfExtents` for a `Box` region. It describes `min` and `max` of an attribute as `number or text`, and refuses an index where the schema has no list.
