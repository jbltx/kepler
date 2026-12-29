---
default: minor
---

# Models load from `.gltf` files, with buffers and pictures in other files or in `data:` URIs

`Model::from_gltf` reads a GLB or the JSON of a `.gltf` file, and asks a function of yours for each
file that a URI names. A model that requires an extension is refused with that extension's name.
`cargo xtask gltf-samples` fetches the Khronos sample models, CC0 or CC-BY 4.0 only, and checks
what each reads as.
