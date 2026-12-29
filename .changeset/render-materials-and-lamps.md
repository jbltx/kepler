---
default: minor
---

# Surfaces can be rough or smooth, dielectric or metal, and lamps light them

The renderer lit every surface the same way, with one sun. Now each surface has a material, lit by GGX as glTF's metallic-roughness model has it, and up to eight lamps light a frame besides the sun.

- `Thing` and `Figure` have a new field `material: Material`, with `roughness` and `metalness` from 0 to 1. `Material::PLAIN`, a plastic with a soft shine, is what they had before. A struct literal of either needs the field now.
- `Figure::surface` is glTF's metallic-roughness picture: roughness in green, metalness in blue. It multiplies the material.
- `Renderer::set_lights` takes `Light`s: a bulb (`Beam::Around`) or a spot (`Beam::Cone`), with a colour, a strength and a reach. A frame keeps the `LIGHTS` nearest to the eye. Lamps cast no shadows.
- Post passes read the new input `post::SURFACE`: roughness in red, metalness in green. `post::INPUTS` has four names now.
- `kepler_render::brdf` has the model in Rust, and its split-sum table, for shaders that filter an environment.
- The diffuse light keeps energy: a white surface in a white furnace gives back what it gets, where glTF's `1 - F(v·h)` gives up to a fifth more.
- Pictures look a little different: a surface now reflects the sky, and its sun shine has the GGX shape.
- The `materials` sample shows a grid from rough to smooth and from dielectric to metal, pictures of roughness and metalness, and two lamps.
