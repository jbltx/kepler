---
default: minor
---

# The hub protocol marks paths, names decisions and carries files

`kepler-protocol` speaks version 2. Paths in the hub's log are marked as data, because an agent picks the keys that it creates. A decision has an id and can be withdrawn. Files that aren't JSON can be uploaded and read as base64. The protocol has an event without an author for a change made without the hub. The hub doesn't send it yet. A hub that can't do something yet answers `unsupported`.
