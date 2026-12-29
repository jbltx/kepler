---
default: minor
---

# The renderer says what a frame cost, and every render sample shows it

`Renderer::stats` gives the draw calls, triangles, lights in sight, shadow views, the fullest cluster, the memory of the targets and, after `Renderer::set_measured`, the time of each pass on the graphics card where it has timestamps. Without timestamps the times say they are missing. Each sample of `samples/render` shows these with its frame rate and a graph at the top right, natively and in a browser. F hides them.
