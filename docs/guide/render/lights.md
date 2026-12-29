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
| `Rectangle` | From a lit rectangle, `size` wide along `across`, on the side that faces `toward`, as a window or a screen |
| `Disc` | From a lit disc of `radius`, on the side that faces `toward` |
| `Tube` | From a lit tube `length` long along `along`, of `radius`, all around, as a fluorescent tube |

A lamp falls with the square of the distance and fades smoothly to nothing at its `reach`: `(1 - (d / reach)^4)^2 / d^2`. `strength` 1 lights a white surface one metre away, or anywhere for a parallel light, as much as a white sun. `temperature(kelvin)` gives the sRGB colour of a black body, such as 2700 for a bulb. A frame keeps every parallel light and the lamps nearest to the eye, up to `LIGHTS` (1024) in all. A light with `shadows` casts them, see [Shadows](#shadows), and a spot with a `cookie` shines through a picture. The last three are [area lights](#area-lights).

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

## Area lights

A rectangle, a disc or a tube around `at`. Each gives out as much light in all as a bulb of the same `strength`: 4π times its intensity. A flat one gives it to its front only, `4 cos θ` times what the bulb gives at `θ` from its normal, and a tube `4 sin θ / π` times at `θ` from its axis. Its light fades to nothing at `reach` from its middle, and clusters cull it as a sphere of that reach. A side below 1 mm counts as 1 mm.

They shine with linearly transformed cosines (Heitz, Dupuy, Hill and Neubelt, 2016). A 3 × 3 matrix bends a cosine until it looks like the shine of GGX for one roughness and view. A cosine over a polygon has a closed form, so the polygon goes through the inverse of the matrix and is integrated there. `area::LTC` holds the inverse for 32 roughnesses and 32 views, and `brdf::split_sum` scales the result, as for the light around.

- A rectangle is its four corners.
- A disc is the regular octagon of the same area.
- A tube is the rectangle through its axis, as wide as the tube, that turns to face each point. From afar, that is what a cylinder shows. Its ends give no light.
- A polygon partly below the horizon of a point is cut as a sphere of the same vector form factor would be (Snyder 1996), with no clipping.
- Each edge adds `θ / sin θ` from Hill and Heitz's fit (2017), not `atan2`: the edges of a small polygon nearly cancel, and the error of `atan2` on a graphics card would not.

The light that enters a surface and comes out again is the same integral with no matrix, times what the shine leaves at the polygon's average angle.

`area.wgsl` is the shader. `area.rs` has the same in Rust, and the fit in `area/fit.rs`: Nelder and Mead's simplex on Heitz et al.'s error, from the roughest row down, each cell from its neighbour's. `make_the_table` prints the table again.

### The numbers

`area/tests.rs`. The error of a light is measured against the light that arrives at the point, what a white matt surface would give back, or the light given back if that is more. So the dark side of a sharp shine counts, but not as a share of nothing.

**Against many samples over the light.** 12 places around each light, a dielectric and a metal at each. The diffuse light comes from 65 536 points over the light, and the shine from 196 608 rays that GGX sends, each traced to the true rectangle, disc or cylinder:

| Light | Roughness 0.1 | 0.25 | 0.5 | 1 |
|---|---|---|---|---|
| Rectangle, mean / most | 0.07 % / 0.4 % | 0.4 % / 2.1 % | 1.8 % / 6.2 % | 0.4 % / 2.1 % |
| Disc | 0.06 % / 0.4 % | 0.3 % / 2.3 % | 1.8 % / 7.0 % | 0.6 % / 3.7 % |
| Tube, 1.5 m by 5 cm | 0.4 % / 2.1 % | 0.9 % / 3.9 % | 2.2 % / 6.6 % | 0.8 % / 2.4 % |

The test allows 3 % on average and 10 % at most, and 1 % and 5 % at roughness 1. Most of the error is the fit itself: a table of 64 × 64 changes none of these by more than a tenth.

**Shrunk to a point.** Rectangles, discs and tubes of a centimetre or two:

| Test | What holds |
|---|---|
| `an_area_light_gives_out_as_much_light_as_a_bulb_of_the_same_strength` | Through a sphere of 4 m around each, of 40 000 points: 4π times the bulb's intensity within 0.01 %, also for the large ones |
| `an_area_light_shrunk_to_a_point_lights_as_a_bulb` | At 150 points, the light that arrives is the bulb's times `4 cos θ` or `4 sin θ / π` within 0.09 %. What a dielectric gives back is within 0.6 % on average. A metal's shine is within the fit of LTC to GGX at that angle: 5.5 % on average at roughness 0.5, 1.3 % at 1 |

**The rest:**

| Test | What holds |
|---|---|
| `a_sphere_cut_at_the_horizon_gives_what_its_samples_give` | Snyder's formula, against 160 000 samples over caps of 4 sizes at 8 angles to the horizon |
| `the_fit_of_the_angle_over_its_sine_holds` | Within 0.1 % from 0 to 3.1 rad |
| `the_table_is_the_fit` | 5 cells fitted again: the table is as near the lobe, by the error of the fit |
| `a_small_table_has_the_corners_of_the_large_one` | A table of 2 × 2 from the same fit and printer: its rough corner is that of `LTC` within 0.01, and each cell is finite and can be inverted |
| `the_shader_gives_the_same_light` | `area.wgsl` on the graphics card, 960 cases of 4 lights: what `area.rs` gives within 0.5 % of the light that arrives. A machine without a graphics card checks only the calls |
| `a_flat_light_gives_nothing_behind_it_and_a_tube_nothing_on_its_axis` | And nothing beyond its reach |

## Shadows

Every kind of light casts shadows from views that the frame draws depth into, and all views share one atlas.

| Light | Views |
|---|---|
| The sun, and a `Parallel` light | 4 cascades, each further from the eye, to `View::shadows` beyond the target |
| `Around` | A cube: 6 faces, from 1/200 of its reach to its reach |
| `Cone` up to `WIDEST_SPOT` (1.3 rad) | One perspective view over its cone |
| A wider `Cone` | A cube, as a bulb |
| An area light | A cube at its middle, with soft shadows |

The sun casts only above the horizon. A parallel light and a lamp cast only with `shadows: true`.

**The atlas** has pages of 2048 × 2048 texels, 32-bit depth, 16 MiB each. Each view gets a square tile, a power of two from 128 to 1024. Tiles go largest first, each in Morton order inside the one of the size before, so they never overlap and leave no gap.

**The budget.** `Renderer::set_shadow_budget` takes a `ShadowBudget`: the most views a frame draws (40 by default, at most 256) and the pages (2 by default, at most 8). A frame picks:

1. The sun, then each parallel light with shadows in their order, then the lamps the view may see, those whose reach looks largest from the eye first.
2. A light that doesn't fit in the views left casts none. A later one with fewer views may.
3. Cascades want 1024, a cube's faces up to 512 and a spot up to 1024, less the smaller the lamp looks. While the tiles don't fit in the pages, the last light with a tile above 128 gets half of it.

`shadow::Plan::new` gives the same in Rust: which lights cast, and their tiles. A scene can check its budget without a graphics card.

**Stable cascades.** The splits blend the logarithm of the depth (75 %) with the depth. A cascade is the sphere around its share of the view, so it keeps its size as the view turns. Its middle moves in whole texels, so its texels stay where they were. A point reads the first cascade that reaches past it, and nothing beyond the last.

**Against acne and leaks.** Each point is lifted along its normal by a texel where it faces the light and by three where the light grazes it, a texel of a perspective view growing with the distance. It reads 3 × 3 samples, filtered, inside its tile: each tile has a border of 2 texels, and a cascade one more for its middle that moves. The shadow pass draws both sides of each triangle.

**Soft shadows.** An area light softens its shadows with its size, as Fernando's percentage-closer soft shadows (2005) do. In the face of its cube that holds a point, 8 samples on a spiral find the mean depth of what stands between, then 16 filter over the half shadow that a light of its radius casts past that: the disc of the same area, or for a tube half way between its half length and its radius. A filter reaches at most a quarter of its tile. Each sample compares with the depth of the surface's own plane where its ray meets it, not with the point's, so a wide filter doesn't shade its own surface. Where all 8 find something between and the filter would be no wider than the search, the point is in the full shadow, and the filter is skipped.

**What they cost.** The renderer compiles the scene's shader twice: with the code of area lights, and without. A frame draws with the first only if one of its lamps is an area light, so a scene without them pays nothing for them: that code needs registers on every pixel, also where no area light reaches. The shader with area lights is made the first time a frame needs it. The polygon of a light keeps no array: each corner comes from the last by a turn, because a graphics card keeps an array it indexes in a loop in slow memory.

**Culling.** A view draws only the things and figures whose sphere meets its volume, depth included. What lies outside would draw nothing into its tile, so this changes no pixel. `Plan::drawn_into` gives the same list in Rust.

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

Area lights 3.6 m above the floor, against rays from each pixel's point to 144 points of the light, weighed by the light each gives. Where rays see part of the light, the half shadow:

| Light | Pixels | Mean error | Half shadow: pixels | Its mean error | Between light and shadow | Acne | Leaks |
|---|---|---|---|---|---|---|---|
| Rectangle, 1.6 × 1 m | 23 608 | 0.035 | 6 088 | 0.085 | 87 % | 0 | 0 |
| Disc of 0.6 m | 23 452 | 0.033 | 5 578 | 0.088 | 89 % | 0 | 0 |
| Tube, 1.6 m | 16 767 | 0.029 | 2 847 | 0.101 | 69 % | 1 of 12 154 | 0 |
| Rectangle, 0.1 m | 23 412 | 0.004 | 491 | 0.137 | 74 % | 0 | 0 |

The tests allow a mean error of 0.05, 0.12 in the half shadow (0.15 for the tube, which is long and thin, where the filter is round), and 60 % between. The small light must keep its half shadow under 600 pixels.

The tests allow 0.2 % acne and 1 % leaks. They catch a wrong shader, broken by hand:

| Broken | Fails |
|---|---|
| No lift along the normal | Acne 32 to 50 % for every light |
| Lifted 8 times as far | Leaks 10 to 33 % for the sun, parallel lights and bulbs |
| The faces of a cube for -Y and +Y swapped | Leaks 17 % for the bulb and 26 % for the wide spot |
| Only the last cascade | Leaks 1 % for the parallel light |
| Cascades that don't snap to texels (Rust) | A point moves 25 texels inside its cascade |
| Area lights of no size: hard shadows | Half shadow error 0.26, and 2 % between, for every shape |
| Culling that sees spheres as points | `culling_the_casters_changes_no_pixel` fails |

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
| `the_soft_measure_scores_the_rays_and_counts_what_is_wrong` | The measure of soft shadows, on pictures made from the rays: right ones score no error, hard ones miss the half shadow by more than 0.15 with none between, and turned ones count each lit pixel as acne and each shadowed one as a leak |
| `a_view_of_the_shadows_draws_only_what_may_cast_into_it` | A spot draws the ball in its cone and a box that reaches in, not those beside, behind or beyond it. 60 lights and 400 things: each thing with a point inside a view is drawn into it, and the 40 views draw 3 247 of 16 000 |
| `culling_the_casters_changes_no_pixel` | On the graphics card: 41 lights of every kind and 154 things and figures, the picture with culling is the one without, to the bit |
| `every_kind_of_light_casts_shadows_within_the_budget` | `lighting`: the moon, every spot and every area light cast, and the lamps nearest the eye fill the 40 views |

A machine without a graphics card checks the calls of the tests that draw.

## Next

Each is its own PR, as they change the same shader.

- Intensity in physical units, with an exposure.
- Soft shadows that stretch along a tube, not round.
- A cube of five faces for a flat area light, which gives nothing behind it.
- Shadows that keep their tiles across frames, so that a lamp whose map didn't change costs nothing.
