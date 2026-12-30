---
default: patch
---

# Smaller copies of a texture keep its brightness and its edges

The mipmaps of base-colour and emissive textures average light, not sRGB bytes, so a textured surface no longer darkens in the distance. Textures with an odd width or height count their last column and row too.
