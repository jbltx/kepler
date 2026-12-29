---
default: minor
---

# Characters keep the roughness and metalness of their glTF material

`kepler-anim` reads `roughnessFactor`, `metallicFactor` and `metallicRoughnessTexture` into `Part`, and the player passes them to `Figure::material` and `Figure::surface`. A model was plain plastic before.
