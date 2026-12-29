---
title: Lights and shadows
order: 3
section: render
---

# Lights

`Renderer::set_lights` takes any number of `Light`s besides the sun of the `View`. A `Beam` says how each shines:

| Beam | Light |
|---|---|
| `Around` | From a point, all around, as a bulb |
| `Cone` | From a point in a cone, full inside `inner`, none beyond `outer`, as a spot or a torch |
| `Parallel` | From far away along `toward`, the same everywhere, as the moon. Any number of them |

A lamp falls with the square of the distance and fades smoothly to nothing at its `reach`: `(1 - (d / reach)^4)^2 / d^2`. `strength` 1 lights a white surface one metre away, or anywhere for a parallel light, as much as a white sun. `temperature(kelvin)` gives the sRGB colour of a black body, such as 2700 for a bulb. A frame keeps every parallel light and the lamps nearest to the eye, up to `LIGHTS` (1024) in all. A light with `shadows` casts them, see [Shadows](#shadows), and a spot with a `cookie` shines through a picture.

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

## Shadows

Every kind of light casts shadows from views that the frame draws depth into, and all views share one atlas.

| Light | Views |
|---|---|
| The sun, and a `Parallel` light | 4 cascades, each further from the eye, to `View::shadows` beyond the target |
| `Around` | A cube: 6 faces, from 1/200 of its reach to its reach |
| `Cone` up to `WIDEST_SPOT` (1.3 rad) | One perspective view over its cone |
| A wider `Cone` | A cube, as a bulb |

The sun casts only above the horizon. A parallel light and a lamp cast only with `shadows: true`.

**The atlas** has pages of 2048 × 2048 texels, 32-bit depth, 16 MiB each. Each view gets a square tile, a power of two from 128 to 1024. Tiles go largest first, each in Morton order inside the one of the size before, so they never overlap and leave no gap.

**The budget.** `Renderer::set_shadow_budget` takes a `ShadowBudget`: the most views a frame draws (40 by default, at most 256) and the pages (2 by default, at most 8). A frame picks:

1. The sun, then each parallel light with shadows in their order, then the lamps the view may see, those whose reach looks largest from the eye first.
2. A light that doesn't fit in the views left casts none. A later one with fewer views may.
3. Cascades want 1024, a cube's faces up to 512 and a spot up to 1024, less the smaller the lamp looks. While the tiles don't fit in the pages, the last light with a tile above 128 gets half of it.

`shadow::Plan::new` gives the same in Rust: which lights cast, and their tiles. A scene can check its budget without a graphics card.

**Stable cascades.** The splits blend the logarithm of the depth (75 %) with the depth. A cascade is the sphere around its share of the view, so it keeps its size as the view turns. Its middle moves in whole texels, so its texels stay where they were. A point reads the first cascade that reaches past it, and nothing beyond the last.

**Against acne and leaks.** Each point is lifted along its normal by a texel where it faces the light and by three where the light grazes it, a texel of a perspective view growing with the distance. It reads 3 × 3 samples, filtered, inside its tile: each tile has a border of 2 texels, and a cascade one more for its middle that moves. The shadow pass draws both sides of each triangle.

**Cookies.** `Renderer::set_cookies` takes up to `COOKIES` (8) pictures, scaled to 256 × 256, sRGB. A spot up to `WIDEST_SPOT` with `cookie: Some(i)` multiplies its light by picture `i`, stretched over the square around its cone, its top toward the spot's up. A spot with a cookie and no shadows has a view without a tile, which costs nothing of the budget.

### The numbers

`shadow/tests.rs`. On a graphics card, each light lights a floor with two boxes standing on it and a ball above it. A ray from each pixel's point on the floor to the light says whether it is lit, and so do rays from 8 points around it, 4 texels away. Where all agree, the pixel counts: as acne if it should be lit but the light is mostly gone, as a leak if it should be shadowed but the light mostly comes through. A box standing on the floor shows a shadow that leaves its caster.

| Light | Lit pixels | Shadowed pixels | Acne | Leaks |
|---|---|---|---|---|
| Sun, cascades | 46 464 | 523 | 0 | 0 |
| Parallel light, cascades | 46 108 | 1 000 | 0 | 0 |
| Bulb, cube | 11 485 | 3 582 | 0 | 0 |
| Spot, one view | 4 388 | 811 | 0 | 0 |
| Spot of 1.5 rad, cube | 11 318 | 3 284 | 0 | 0 |

The tests allow 0.2 % acne and 1 % leaks. They catch a wrong shader, broken by hand:

| Broken | Fails |
|---|---|
| No lift along the normal | Acne 32 to 50 % for every light |
| Lifted 8 times as far | Leaks 10 to 33 % for the sun, parallel lights and bulbs |
| The faces of a cube for -Y and +Y swapped | Leaks 17 % for the bulb and 26 % for the wide spot |
| Only the last cascade | Leaks 1 % for the parallel light |
| Cascades that don't snap to texels (Rust) | A point moves 25 texels inside its cascade |

In Rust, also on CI:

| Test | What holds |
|---|---|
| `tiles_never_overlap_and_stay_inside_the_budget` | Up to 300 lights of every kind, 8 budgets: no two tiles overlap, each lies in its page and the budget, and a full budget is used |
| `the_sun_comes_first_then_parallel_lights_then_the_largest_lamps` | The order of the budget, and a light that doesn't fit leaves room for the next |
| `when_the_pages_are_full_the_last_lights_get_smaller_tiles_first` | The tiles of the last lights shrink first, and all fit |
| `lamps_the_view_cannot_see_cast_no_shadows` | Behind the eye or beside the view, unless its reach comes in |
| `each_cascade_holds_its_share_of_the_view` | 50 views of any angle and shape: the corners of each share lie inside the tile but its border |
| `cascades_move_in_whole_texels_and_keep_their_size_as_the_view_turns` | As the view moves, a point stays within 0.02 of the same place in its texel. As it turns, texels keep their size |
| `a_point_is_inside_the_face_of_the_cube_that_the_shader_picks` | 20 000 ways and distances |
| `a_spot_sees_its_whole_cone_and_a_wide_one_casts_as_a_bulb` | The edge of the cone lies inside the view, for cones up to 1.3 rad |
| `a_cookie_shapes_the_light_of_a_spot` | On the graphics card: a cookie with a white top left quarter lights only that quarter of the spot's circle, its top toward the spot's up. 0 wrong pixels |
| `the_measures_count_acne_leaks_and_wrong_cookies` | The measure itself, on pictures made from the rays: right ones score no acne, leak or wrong cookie, and wrong ones are each counted |
| `every_kind_of_light_casts_shadows_within_the_budget` | `lighting`: the moon and every spot cast, and 4 lamps nearest the eye fill the 40 views |

A machine without a graphics card checks the calls of the tests that draw.

## Next

Each is its own PR, as they change the same shader.

- Area lights: rectangles, discs and tubes with linearly transformed cosines, soft shadows.
- Intensity in physical units, with an exposure.
- Each type against a reference integration.
- Shadows that keep their tiles across frames, so that a lamp whose map didn't change costs nothing.
