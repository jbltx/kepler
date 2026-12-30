---
default: patch
---

# Stats keep the newest cluster count, and mip coverage doesn't overflow on 32-bit

When frames with and without culling answered together, the fullest cluster count could stay stale.
Mip maps of long, narrow textures no longer overflow on wasm32.
