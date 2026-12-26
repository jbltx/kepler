---
default: minor
---

# The hub protocol marks paths, names decisions and carries files

`kepler-protocol` speaks version 2. Paths in the hub's log are marked as data, because an agent picks the keys that it creates. A decision has an id and can be withdrawn. Files that aren't JSON can be uploaded and read as base64. A change made without the hub has its own event and no author. A hub that can't do something yet answers `unsupported`.
