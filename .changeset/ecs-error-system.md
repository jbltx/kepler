---
default: minor
---

# Every error of a tick names the system

`Error::Codec` now has a `system` field, like `Error::NonFinite`. When `Schedule::tick` stops, both name the system that ran last, so a part that can't be saved after a system ran points at that system. Outside a tick, such as in `World::load` or `World::save`, the system is `unknown`. Code that builds or matches `Error::Codec { part, error }` needs the new field or `..`.
