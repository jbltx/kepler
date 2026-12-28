---
default: patch
---

# GLB models show only their scene, with the right normals

A GLB file now shows the meshes of its scene, not every mesh it holds. Normals stay square to a surface that is scaled more along one axis than another, and a mesh without normals gets flat ones, as glTF asks.
