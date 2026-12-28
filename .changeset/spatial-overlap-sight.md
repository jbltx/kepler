---
default: minor
---

# Who is near, in a cone or in sight

`kepler-spatial` answers `overlap_sphere`, `overlap_cone` and `line_of_sight` (UGAS §17.2). A `SpatialFilter` takes tags, an affiliation with the default team model, and a cap. Results come in creation order. `kepler-ugas` adds `View::team`, `View::born` and `Affiliation::admits`.
