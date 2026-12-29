---
default: minor
---

# Area lights can show their own shape

`Beam::Rectangle`, `Beam::Disc` and `Beam::Tube` have a new field, `visible`. With `true`, the renderer draws the light's shape: its lit side glows with the light's own radiance, as bright as its shine on a mirror, so bloom spreads it and probes see it. The back of a rectangle or a disc, and the ends of a tube, are dark. The shape casts no shadow. With `false` the picture is as before. `Beam::shows` says whether a light is drawn.

Code that builds these beams must now set `visible`.
