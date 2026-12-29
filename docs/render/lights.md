# Lights

`Renderer::set_lights` takes any number of `Light`s besides the sun of the `View`. A `Beam` says how each shines:

| Beam | Light |
|---|---|
| `Around` | From a point, all around, as a bulb |
| `Cone` | From a point in a cone, full inside `inner`, none beyond `outer`, as a spot or a torch |
| `Parallel` | From far away along `toward`, the same everywhere, as the moon. Any number of them |

A lamp falls with the square of the distance and fades smoothly to nothing at its `reach`: `(1 - (d / reach)^4)^2 / d^2`. `strength` 1 lights a white surface one metre away, or anywhere for a parallel light, as much as a white sun. `temperature(kelvin)` gives the sRGB colour of a black body, such as 2700 for a bulb. A frame keeps every parallel light and the lamps nearest to the eye, up to `LIGHTS` (1024) in all. They cast no shadows yet.

## Clustered forward

As [#501](https://github.com/jbltx/kepler/issues/501) decided. The view is cut into 16 × 9 tiles across the picture and 24 slices in depth, from the near plane to the far one, each slice deeper than the last by the same ratio. A tile is a share of the picture, so the grid is the same at any size.

1. A compute pass, one thread for each of the 3456 clusters, lists the lamps that may reach it: those whose sphere meets the cluster's box, and for a spot narrower than a half space, whose cone meets the sphere around the box (Wronski, "Cull that cone", 2016). The lamps come nearest first, so a full cluster, at 128, keeps the nearest.
2. The forward pass finds the cluster of each pixel from its place in the world, not from the pixel, so a jittered picture finds the same one. It reads every parallel light, then the lamps of its cluster.

The faces of a probe's cube read every lamp, as their clusters would be those of another view.

`cluster.wgsl` is the shader and `cluster.rs` the same in Rust. `Clusters::new` gives what the graphics card lists, such as to check that a scene stays within the budget of a cluster.

## The numbers

| Test | What holds |
|---|---|
| `a_point_lies_in_the_box_of_its_cluster` | For 20 000 points from the near plane to 120 m, the box of the cluster a pixel picks holds the point |
| `culling_never_leaves_out_a_lamp_that_reaches_a_point` | 300 bulbs and spots, some cones wider than a half space, 50 000 points: every lamp that gives a point light is in its cluster. A pixel reads 15 lamps or fewer on average |
| `a_spot_lists_fewer_clusters_than_a_bulb_of_the_same_reach` | A spot of 0.3 radians lists under a quarter of the clusters of a bulb |
| `the_graphics_card_lists_what_the_rust_lists` | The compute pass lists the same lamps as the Rust, in all 3456 clusters |
| `culling_changes_no_pixel` | 256 lamps over a floor: the picture with culling is the picture that reads every lamp, to the bit |
| `a_black_body_lies_on_the_planckian_locus` | The colour of a black body is within 0.0015 of the Planckian locus of Kim et al. from 2500 K up, and 0.005 below |
| `lighting` sample | No cluster is over its budget. `--bench` and `run.mjs bench` hold its 256 lamps to the frame budget of 8 ms |

A machine without a graphics card checks the calls of the last two, and the Rust of the rest.

## Next

Each is its own PR, as they change the same shader.

- Cascaded shadow maps with stable cascades for parallel lights.
- Cube shadow maps for bulbs, perspective ones for spots, a cookie for spots.
- A shadow atlas shared by all lights, with a budget per frame.
- Area lights: rectangles, discs and tubes with linearly transformed cosines, soft shadows.
- Intensity in physical units, with an exposure.
- Each type against a reference integration, and shadows against a known occluder.
