---
default: minor
---

# A predicting client can cancel a request locally, and reconnect in a new epoch

`kepler_ugas::prediction::cancel` ends every node of a request on the client at once: its cost and cooldown stay, and each replay and each State that still holds the node ends it again until the authority has resolved it (UGAS §8.8.5). `prediction::reconnect` retires the epoch: the speculation, the request identities and the watermark are gone, Bases start at 1 again, and the client predicts nothing until an update of the new epoch (UGAS §13.8.6). `View::active` lists the grants whose abilities run.
