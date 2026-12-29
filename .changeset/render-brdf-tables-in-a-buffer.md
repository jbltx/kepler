---
default: minor
---

# The scene pass is fast again with PBR

The BRDF's split-sum table was an array in the shader's code, as `var<private>`, so every pixel filled its own copy of 2 KiB before it shaded. On an M1 Max that made the scene pass of `occlusion` 22 times slower. The table is now in a read-only storage buffer, and a pixel reads the part of the energy-keeping diffuse light that depends only on the eye once, not once per light.

- `brdf::wgsl` takes the group and binding of the buffer: `brdf::wgsl(group, binding)`. `brdf::tables` makes the buffer, `brdf::TABLES` is its type in a layout, and `brdf::table_bytes` gives what it holds.
- `brdf.wgsl` has `seen` and `reflected_seen`, for a shader that lights a pixel with many lights. `reflected` gives the same as before.
- Pictures don't change.
