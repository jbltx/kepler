---
default: minor
---

# The hub can answer audits, retros and blocks of the project

Two new requests. `look` asks what the log says, as `kepler audit` and `kepler retro` do, and the answer `looked` holds their JSON. `readBlock` reads the files of one block in a registry folder of the project, and the answer `block` holds them. A hub that can't answer refuses them as unsupported. The protocol is now version 8.
