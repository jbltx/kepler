---
default: minor
---

# A predicted request can have dependent nodes

`kepler_ugas::prediction::predict_group` makes one request of a root and its same-frame dependents. They share the Base and the Seed, and each draws from the stream of its own Sub. A node that fails its check isn't predicted, nor are its descendants, and a replay drops them for good while their siblings stay. A group that doesn't fit the frame's action bound goes to the authority whole. `update` wants one outcome entry per node, and refuses an accepted node whose parent is rejected. The authority serves a group with `serve_group`. `Reconciled::Applied::dropped` now names each dropped node by Base and Sub.
